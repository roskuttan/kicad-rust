//! The documents in a file: boards, sheets, and parts of libraries. A file has one of them, all
//! sheets of a schematic, or a whole project as an archive.

use crate::record::{Group, Origin, Record};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::io::{Cursor, Read};

/// Larger files are not read out of an archive.
const LARGEST: u64 = 512 << 20;

/// How deep documents are looked for in others.
const DEPTH: u32 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Sheet,
    Symbol,
    Board,
    Footprint,
}

/// One drawing.
#[derive(Clone, Debug)]
pub struct Document {
    pub kind: Kind,
    /// Its name in the file, or the name of the file in an archive.
    pub title: String,
    /// Sheets of the same schematic have the same number here.
    pub group: usize,
    pub origin: Origin,
    /// Everything else, such as `layers` and `DRCRULE`.
    pub content: Map<String, Value>,
    pub shapes: Vec<String>,
    /// Values of a part in a library, such as its name.
    pub values: Vec<(String, String)>,
}

/// What was found in a file.
#[derive(Clone, Debug, Default)]
pub struct File {
    pub documents: Vec<Document>,
    /// Names of files in an archive that could not be read.
    pub broken: Vec<String>,
}

impl File {
    /// Reads a file. `None` if it is not one of EasyEDA.
    pub fn read(data: &[u8]) -> Option<File> {
        let mut file = File::default();
        let mut groups = 0;
        file.add(data, "", DEPTH, &mut groups);
        (!file.documents.is_empty()).then_some(file)
    }

    pub fn all(&self, kind: Kind) -> impl Iterator<Item = &Document> {
        self.documents.iter().filter(move |d| d.kind == kind)
    }

    fn add(&mut self, data: &[u8], name: &str, depth: u32, groups: &mut usize) {
        let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
        if data.starts_with(b"PK\x03\x04") {
            if depth > 0 {
                self.unpack(data, depth - 1, groups);
            }
            return;
        }
        // Do not try to read a large file of another kind.
        let first = data.iter().find(|b| !b.is_ascii_whitespace());
        if !matches!(first, Some(b'{' | b'[')) {
            return;
        }
        match serde_json::from_slice::<Value>(data) {
            Ok(value) => {
                *groups += 1;
                self.find(value, name, *groups, depth);
            }
            Err(_) if !name.is_empty() => self.broken.push(name.to_owned()),
            Err(_) => {}
        }
    }

    fn unpack(&mut self, data: &[u8], depth: u32, groups: &mut usize) {
        let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(data)) else { return };
        let name = |n: Result<std::borrow::Cow<str>, _>| n.ok().map(std::borrow::Cow::into_owned);
        let mut names: Vec<(String, usize)> =
            archive.file_names().enumerate().filter_map(|(i, n)| Some((name(n)?, i))).collect();
        names.sort();
        for (name, at) in names {
            let end = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
            if !matches!(end.as_str(), "json" | "zip") {
                continue;
            }
            let Ok(entry) = archive.by_index(at) else {
                self.broken.push(name);
                continue;
            };
            let mut content = Vec::new();
            if entry.take(LARGEST).read_to_end(&mut content).is_err() {
                self.broken.push(name);
                continue;
            }
            let short = name.rsplit('/').next().unwrap_or(&name);
            let short = short.rsplit_once('.').map_or(short, |(n, _)| n);
            self.add(&content, short, depth, groups);
        }
    }

    /// Looks for documents in a value. `title` is for those that have none.
    fn find(&mut self, value: Value, title: &str, group: usize, depth: u32) {
        let mut object = match value {
            Value::Object(o) => o,
            Value::Array(all) => {
                all.into_iter().for_each(|v| self.find(v, title, group, depth));
                return;
            }
            // Documents in others are often written as a text.
            Value::String(s) if depth > 0 => {
                if let Ok(v @ Value::Object(_)) = serde_json::from_str(&s) {
                    self.find(v, title, group, depth - 1);
                }
                return;
            }
            _ => return,
        };
        let own = ["title", "name"].iter().find_map(|k| object.get(*k)?.as_str());
        let title = own.filter(|t| !t.trim().is_empty()).unwrap_or(title).trim().to_owned();
        if object.get("shape").is_some_and(Value::is_array) {
            self.documents.extend(Document::read(object, title, group));
            return;
        }
        if depth == 0 {
            return;
        }
        for key in ["schematics", "dataStr", "result", "packageDetail", "subparts"] {
            if let Some(v) = object.remove(key) {
                self.find(v, &title, group, depth - 1);
            }
        }
    }
}

/// A value that may be written as a text.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

impl Document {
    fn read(mut content: Map<String, Value>, title: String, group: usize) -> Option<Document> {
        let shapes = match content.remove("shape") {
            Some(Value::Array(all)) => {
                let line = |v| if let Value::String(s) = v { Some(s) } else { None };
                all.into_iter().filter_map(line).collect()
            }
            _ => Vec::new(),
        };
        // Old files have the head as a line: the type, the version, then the origin of parts.
        let (mut number, mut origin) = (String::new(), Origin::default());
        let mut values = Vec::new();
        match content.get("head") {
            Some(Value::Object(head)) => {
                number = head.get("docType").map(text).unwrap_or_default();
                let at = |k: &str| crate::record::number(&text(head.get(k)?));
                origin = Origin { x: at("x").unwrap_or(0.0), y: at("y").unwrap_or(0.0) };
                if let Some(Value::Object(all)) = head.get("c_para") {
                    let pair = |(k, v): (&String, &Value)| (k.clone(), text(v));
                    values = all.iter().map(pair).collect();
                }
            }
            Some(Value::String(line)) => {
                let r = crate::record::Record::new(line);
                number = r.text(0).to_owned();
                if matches!(r.text(0), "2" | "4") {
                    origin =
                        Origin { x: r.number(2).unwrap_or(0.0), y: r.number(3).unwrap_or(0.0) };
                    values = crate::record::pairs(r.text(4));
                }
            }
            _ => {}
        }
        if number.is_empty() {
            number = content.get("docType").map(text).unwrap_or_default();
        }
        let kind = match number.as_str() {
            "1" => Kind::Sheet,
            "2" => Kind::Symbol,
            "3" | "14" => Kind::Board,
            "4" => Kind::Footprint,
            _ => return None,
        };
        Some(Document { kind, title, group, origin, content, shapes, values })
    }

    /// The names of all parts. Units of a part count as the part, too.
    pub fn designators(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        for line in self.shapes.iter().filter(|l| l.starts_with("LIB~")) {
            for l in &Group::new(line).lines {
                let r = Record::new(l);
                let name = match (r.kind(), r.text(1)) {
                    ("T", "P") => r.text(12),
                    ("TEXT", "P") => r.text(10),
                    _ => continue,
                };
                if !name.contains(|c: char| c.is_ascii_digit()) {
                    continue;
                }
                if let Some((part, _)) = name.rsplit_once('.') {
                    out.insert(part.to_owned());
                }
                out.insert(name.to_owned());
            }
        }
        out
    }

    /// The lines of a list, such as `layers`.
    pub fn lines(&self, name: &str) -> impl Iterator<Item = &str> {
        let all = self.content.get(name).and_then(Value::as_array);
        all.into_iter().flatten().filter_map(Value::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_in_others() {
        let sheet = r#"{\"head\":{\"docType\":\"1\",\"x\":\"5\"},\"shape\":[\"W~1\"]}"#;
        let all = format!(
            r#"{{"docType":"5","title":"All","schematics":[{{"docType":"1","title":"One",
            "dataStr":"{sheet}"}},{{"docType":"1","title":"Two","dataStr":{{"head":"1~1.7.5","shape":[]}}}}]}}"#
        );
        let f = File::read(all.as_bytes()).unwrap();
        let titles: Vec<&str> = f.all(Kind::Sheet).map(|d| d.title.as_str()).collect();
        assert_eq!(titles, ["One", "Two"]);
        assert_eq!((f.documents[0].origin.x, f.documents[0].shapes.len()), (5.0, 1));
        let part = r#"{"head":"4~1.7.5~400~300~package`R0603`pre`R?","shape":["PAD~RECT"]}"#;
        let f = File::read(part.as_bytes()).unwrap();
        let d = &f.documents[0];
        assert_eq!((d.kind, d.origin.y, d.values[0].1.as_str()), (Kind::Footprint, 300.0, "R0603"));
        assert!(File::read(b"{\"board\": 1}").is_none() && File::read(b"PK\x03\x04").is_none());
    }
}
