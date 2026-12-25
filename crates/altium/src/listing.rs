//! Project files: which files belong together, and what holds for all of them.

use crate::props::Props;
use crate::sheet::Mode;
use std::collections::{BTreeMap, HashMap};

/// What a `.PrjPcb` file says.
#[derive(Clone, Debug, Default)]
pub struct Listing {
    /// The files, as they are written there.
    pub documents: Vec<String>,
    pub mode: Mode,
    /// Values for texts, by their names in upper case.
    pub values: BTreeMap<String, String>,
    pub variants: Vec<Variant>,
    pub channels: Channels,
}

/// A version of the product in which some parts are others or missing.
#[derive(Clone, Debug, Default)]
pub struct Variant {
    pub name: String,
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub designator: String,
    /// Ids of the sheet symbols and of the part, separated by `\`.
    pub id: String,
    pub not_fitted: bool,
    /// Another part in its place.
    pub library: String,
    pub fields: Vec<(String, String)>,
}

/// How parts on sheets that are used several times are called.
#[derive(Clone, Debug, PartialEq)]
pub struct Channels {
    /// Such as `$Component_$RoomName`.
    pub format: String,
    pub style: i64,
    pub separator: String,
}

impl Default for Channels {
    fn default() -> Channels {
        Channels { format: "$Component_$RoomName".to_owned(), style: 0, separator: "_".to_owned() }
    }
}

impl Channels {
    /// The designator of a part. `names` are those of the sheet symbols above it.
    pub fn designator(&self, own: &str, names: &[&str]) -> String {
        let last = names.last().copied().unwrap_or_default();
        // The first two styles only name the sheet itself.
        let room = if self.style < 2 { last.to_owned() } else { names.join(&self.separator) };
        let letters = |s: &str| s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (prefix, index) = own.split_at(letters(own));
        let (channel, number) = last.split_at(letters(last));
        let alpha = number.parse::<u32>().ok().and_then(|n| char::from_u32(64 + n));
        let alpha = alpha.filter(char::is_ascii_uppercase).map_or(number.to_owned(), String::from);
        // Longer names first, because some start with others.
        let words: [(&str, &str); 7] = [
            ("$ComponentPrefix", prefix),
            ("$ComponentIndex", index),
            ("$Component", own),
            ("$RoomName", &room),
            ("$ChannelPrefix", channel),
            ("$ChannelIndex", number),
            ("$ChannelAlpha", &alpha),
        ];
        let mut out = String::new();
        let mut rest = self.format.as_str();
        while let Some(at) = rest.find('$') {
            out += &rest[..at];
            rest = &rest[at..];
            match words.iter().find(|(w, _)| rest.starts_with(w)) {
                Some((word, value)) => {
                    out += value;
                    rest = &rest[word.len()..];
                }
                None => {
                    out.push('$');
                    rest = &rest[1..];
                }
            }
        }
        out + rest
    }
}

impl Listing {
    /// `None` if this is not a project.
    pub fn read(data: &[u8]) -> Option<Listing> {
        let sections = sections(data)?;
        let mut out = Listing::default();
        for (name, all) in &sections {
            let get = |key: &str| all.get(key).map_or("", String::as_str);
            let number = |key: &str| get(key).trim().parse::<i64>().ok();
            let kind = name.trim_end_matches(|c: char| c.is_ascii_digit());
            match kind {
                "DESIGN" => {
                    out.mode = Mode::of(number("HIERARCHYMODE"));
                    let c = &mut out.channels;
                    if let Some(format) = all.get("CHANNELDESIGNATORFORMATSTRING") {
                        c.format.clone_from(format);
                    }
                    if let Some(separator) = all.get("CHANNELROOMLEVELSEPERATOR") {
                        c.separator.clone_from(separator);
                    }
                    c.style = number("CHANNELROOMNAMINGSTYLE").unwrap_or(0);
                }
                "DOCUMENT" if !get("DOCUMENTPATH").is_empty() => {
                    out.documents.push(get("DOCUMENTPATH").to_owned());
                }
                "PARAMETER" if !get("NAME").trim().is_empty() => {
                    out.values.insert(get("NAME").trim().to_uppercase(), get("VALUE").to_owned());
                }
                "PROJECTVARIANT" => out.variants.push(variant(name, all)),
                _ => {}
            }
        }
        Some(out)
    }

    /// The files of a kind, by their ending in lower case.
    pub fn files<'a>(&'a self, endings: &'a [&'a str]) -> impl Iterator<Item = &'a str> {
        self.documents.iter().map(String::as_str).filter(move |d| {
            let ending = d.rsplit_once('.').map_or("", |(_, e)| e).to_lowercase();
            endings.contains(&ending.as_str())
        })
    }
}

type Section = HashMap<String, String>;

/// The sections in their order, all names in upper case.
fn sections(data: &[u8]) -> Option<Vec<(String, Section)>> {
    let data = data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(data);
    // Other files are not worth reading to their end.
    let start = data.iter().position(|b| !b.is_ascii_whitespace())?;
    if data[start] != b'[' || data.contains(&0) {
        return None;
    }
    let text = match std::str::from_utf8(data) {
        Ok(s) => s.to_owned(),
        Err(_) => ecad_import::letters::latin(data),
    };
    let mut out: Vec<(String, Section)> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            out.push((name.trim().to_uppercase(), Section::new()));
        } else if let (Some((key, value)), Some((_, last))) = (line.split_once('='), out.last_mut())
        {
            last.insert(key.trim().to_uppercase(), value.to_owned());
        }
    }
    out.iter().any(|(name, _)| name == "DESIGN" || name.starts_with("DOCUMENT")).then_some(out)
}

fn variant(section: &str, all: &Section) -> Variant {
    let name = all.get("DESCRIPTION").map_or("", |n| n.trim());
    let name = if name.is_empty() { section } else { name };
    let mut out = Variant { name: name.to_owned(), changes: Vec::new() };
    let count = |key: &str| all.get(key).and_then(|n| n.trim().parse().ok()).unwrap_or(0u32);
    let numbered = |key: &'static str, n: u32| {
        // As many as there can be in a file of any size.
        (1..=n.min(1 << 20)).filter_map(move |i| Some((i, all.get(&format!("{key}{i}"))?)))
    };
    out.changes.extend(numbered("VARIATION", count("VARIATIONCOUNT")).map(|(_, t)| change(t)));
    // Values that differ on the same part.
    for (i, text) in numbered("PARAMVARIATION", count("PARAMVARIATIONCOUNT")) {
        let Some(part) = all.get(&format!("PARAMDESIGNATOR{i}")) else { continue };
        let p = Props::parse(text.as_bytes());
        let field = (p.text("PARAMETERNAME").to_owned(), p.text("VARIANTVALUE").to_owned());
        match out.changes.iter_mut().find(|c| c.designator == part.trim()) {
            Some(c) => c.fields.push(field),
            None => out.changes.push(Change {
                designator: part.trim().to_owned(),
                fields: vec![field],
                ..Change::default()
            }),
        }
    }
    out
}

fn change(text: &str) -> Change {
    let p = Props::parse(text.as_bytes());
    let own = ["DESIGNATOR", "UNIQUEID", "KIND", "ALTERNATEPART"];
    let mut fields: Vec<(String, String)> = p
        .iter()
        .filter(|(k, _)| !own.contains(k))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    fields.sort();
    Change {
        designator: p.text("DESIGNATOR").trim().to_owned(),
        id: p.text("UNIQUEID").trim_start_matches('\\').to_owned(),
        not_fitted: p.int("KIND") == Some(1),
        library: p.text("ALTERNATEPART").to_owned(),
        fields,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project() {
        let text = "\u{feff}[Design]\r\nHierarchyMode=2\r\nChannelRoomNamingStyle=2\r\n\r\n\
            [Document1]\r\nDocumentPath=..\\Sheets\\Top.SchDoc\r\n[Document2]\r\nDocumentPath=A.PcbDoc\r\n\
            [Parameter1]\r\nName=Rev\r\nValue=B\r\n\
            [ProjectVariant1]\r\nDescription=Lite\r\nVariationCount=2\r\n\
            Variation1=Designator=R1|UniqueId=\\ABC\\DEF|Kind=1|AlternatePart=\r\n\
            Variation2=Designator=R2|UniqueId=\\GHI|Kind=0|AlternatePart=\r\n\
            ParamVariationCount=1\r\nParamVariation1=ParameterName=Comment|VariantValue=10k\r\n\
            ParamDesignator1=R2";
        let l = Listing::read(text.as_bytes()).unwrap();
        assert_eq!(l.files(&["schdoc"]).collect::<Vec<_>>(), ["..\\Sheets\\Top.SchDoc"]);
        assert_eq!((l.mode, l.values["REV"].as_str()), (Mode::Hierarchical, "B"));
        let v = &l.variants[0];
        assert_eq!((v.name.as_str(), v.changes.len()), ("Lite", 2));
        assert_eq!((v.changes[0].id.as_str(), v.changes[0].not_fitted), ("ABC\\DEF", true));
        assert!(!v.changes[1].not_fitted);
        assert_eq!(v.changes[1].fields, [("Comment".to_owned(), "10k".to_owned())]);
        assert!(Listing::read(b"(kicad_pcb)").is_none());
        assert!(Listing::read(b"[core]\na=b").is_none());
    }

    #[test]
    fn names_of_channels() {
        let mut c = Channels::default();
        assert_eq!(c.designator("R12", &["Top", "CH3"]), "R12_CH3");
        c.style = 2;
        assert_eq!(c.designator("R12", &["Top", "CH3"]), "R12_Top_CH3");
        c.format = "$ComponentPrefix$ChannelIndex$ComponentIndex$ChannelAlpha$5".to_owned();
        assert_eq!(c.designator("R12", &["CH3"]), "R312C$5");
    }
}
