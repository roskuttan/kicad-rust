//! The files of a project or a library: its drawings, and what is said about them.

use super::row::{self, Row, from_list, from_pair, number, put_styles, text, yes};
use crate::record::base64;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};

/// Larger files are not read out of an archive.
const LARGEST: u64 = 512 << 20;

/// How deep archives are looked for in others.
const DEPTH: u32 = 3;

/// One drawing: a sheet, a board, a symbol or a footprint.
#[derive(Clone, Debug, Default)]
pub struct Document {
    pub id: String,
    pub title: String,
    pub description: String,
    pub rows: Vec<Row>,
    /// Whether larger values of y are further up. On boards they always are.
    pub up: bool,
    /// What else is said about it.
    pub info: Map<String, Value>,
}

impl Document {
    pub fn all<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a Row> {
        self.rows.iter().filter(move |r| r.kind == kind)
    }

    /// A number of what is said about it.
    pub fn about(&self, name: &str) -> Option<f64> {
        self.info.get(name).and_then(number)
    }

    fn says(&self, name: &str) -> Cow<'_, str> {
        self.info.get(name).map_or(Cow::Borrowed(""), text)
    }
}

/// A part one can buy: what a symbol and a footprint make together.
#[derive(Clone, Debug, Default)]
pub struct Device {
    pub title: String,
    pub description: String,
    pub values: Vec<(String, String)>,
}

impl Device {
    pub fn value(&self, name: &str) -> &str {
        find(&self.values, name)
    }
}

/// A value by its name. Empty if there is none.
pub fn find<'a>(all: &'a [(String, String)], name: &str) -> &'a str {
    all.iter().find(|(n, _)| n == name).map_or("", |(_, v)| v.as_str())
}

#[derive(Clone, Debug, Default)]
pub struct Sheets {
    pub id: String,
    pub title: String,
    pub sheets: Vec<Document>,
}

/// A schematic and a board that belong together.
#[derive(Clone, Debug, Default)]
pub struct Pair {
    pub title: String,
    pub schematic: String,
    pub board: String,
}

/// All that was found in a file.
#[derive(Clone, Debug, Default)]
pub struct Archive {
    pub title: String,
    pub symbols: BTreeMap<String, Document>,
    pub footprints: BTreeMap<String, Document>,
    pub devices: BTreeMap<String, Device>,
    pub schematics: Vec<Sheets>,
    pub boards: Vec<Document>,
    pub pairs: Vec<Pair>,
    /// Pictures by their ids, as `data:image/png;base64,...`.
    pub blobs: HashMap<String, String>,
    /// Names of files that could not be read.
    pub broken: Vec<String>,
}

impl Archive {
    /// Reads a file. `None` if it is not one of EasyEDA Pro.
    pub fn read(name: &str, data: &[u8]) -> Option<Archive> {
        let mut loader = Loader::default();
        loader.add(name, data, DEPTH);
        let out = loader.finish();
        let is_empty = out.symbols.is_empty()
            && out.footprints.is_empty()
            && out.devices.is_empty()
            && out.schematics.is_empty()
            && out.boards.is_empty();
        (!is_empty).then_some(out)
    }

    /// The bytes and the type of a picture, which is in the text or elsewhere in the file.
    pub fn picture(&self, source: &str, kind: &str) -> Option<(String, Vec<u8>)> {
        let source = match source.strip_prefix("blob:") {
            Some(id) => self.blobs.get(id)?.as_str(),
            None => source,
        };
        let Some(rest) = source.strip_prefix("data:") else {
            let kind = kind.split(';').next().unwrap_or_default();
            return (!kind.is_empty()).then(|| (kind.to_owned(), base64(source)));
        };
        let (kind, data) = rest.split_once(',')?;
        let kind = kind.split(';').next().unwrap_or_default();
        Some((kind.to_owned(), base64(data)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum Kind {
    Schematic,
    Sheet,
    Board,
    Symbol,
    Footprint,
    Device,
    Pair,
    Blob,
    Poured,
    Letters,
    Other,
}

impl Kind {
    fn of(word: &str) -> Kind {
        match word {
            "SCH_PAGE" => Kind::Sheet,
            "PCB" => Kind::Board,
            "SYMBOL" => Kind::Symbol,
            "FOOTPRINT" => Kind::Footprint,
            "DEVICE" => Kind::Device,
            "SCH" => Kind::Schematic,
            "BOARD" => Kind::Pair,
            "BLOB" => Kind::Blob,
            "POURED" => Kind::Poured,
            "FONT" => Kind::Letters,
            _ => Kind::Other,
        }
    }
}

/// A document as it was in the file.
#[derive(Clone, Debug, Default)]
struct Raw {
    document: Document,
    /// The folder it was in.
    folder: String,
}

#[derive(Default)]
struct Loader {
    raw: Vec<(Kind, Raw)>,
    /// The list of all parts of the project, by their kind and id.
    index: HashMap<String, Map<String, Value>>,
    title: String,
    broken: Vec<String>,
}

/// Whether an archive has a list of what is in it at its top, or all documents in one file.
pub fn is_whole(data: &[u8]) -> bool {
    let archive = data.starts_with(b"PK").then(|| zip::ZipArchive::new(Cursor::new(data)));
    let Some(Ok(archive)) = archive else { return false };
    archive.file_names().any(|n| {
        let Ok(name) = n else { return false };
        match name.split_once('.') {
            Some((name, "json")) => LISTS.contains(&name.trim_end_matches('2')),
            _ => !name.contains('/') && (name.ends_with(".epru") || name.ends_with(".elibu")),
        }
    })
}

/// The last part of a path, without its ending.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(n, _)| n)
}

impl Loader {
    fn add(&mut self, path: &str, data: &[u8], depth: u32) {
        let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
        if data.starts_with(b"PK\x03\x04") {
            if depth > 0 {
                self.unpack(data, depth - 1);
            }
            return;
        }
        let head = &data[..data.len().min(400)];
        let head = String::from_utf8_lossy(head);
        let line = head.trim_start().lines().next().unwrap_or_default();
        let is_old =
            line.strip_prefix('[').is_some_and(|l| l.trim_start().starts_with("\"DOCTYPE\""));
        let is_new = line.starts_with("{\"type\"") && line.contains("||");
        if is_old {
            self.old(path, &String::from_utf8_lossy(data));
        } else if is_new {
            self.new_version(path, &String::from_utf8_lossy(data));
        } else if line.starts_with('{') {
            let name = stem(path).trim_end_matches('2');
            if LISTS.contains(&name) {
                match serde_json::from_slice(data) {
                    Ok(Value::Object(all)) => self.list(all),
                    _ => self.broken.push(path.to_owned()),
                }
            }
        }
    }

    fn unpack(&mut self, data: &[u8], depth: u32) {
        let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(data)) else { return };
        let name = |n: Result<Cow<str>, _>| n.ok().map(Cow::into_owned);
        let mut names: Vec<(String, usize)> =
            archive.file_names().enumerate().filter_map(|(i, n)| Some((name(n)?, i))).collect();
        names.sort();
        for (name, at) in names {
            let end = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
            if !ENDINGS.contains(&end.as_str()) {
                continue;
            }
            let Ok(entry) = archive.by_index(at) else {
                self.broken.push(name);
                continue;
            };
            let mut content = Vec::new();
            // What could be read counts, even if the rest is damaged.
            if entry.take(LARGEST).read_to_end(&mut content).is_err() {
                self.broken.push(name.clone());
            }
            self.add(&name, &content, depth);
        }
    }

    /// Reads the list of what is in the project.
    fn list(&mut self, all: Map<String, Value>) {
        let title = all.get("config").and_then(|c| c.get("title")).or(all.get("title"));
        if self.title.is_empty() {
            self.title = title.map(text).unwrap_or_default().into_owned();
        }
        for (kind, v) in all {
            if let Value::Object(v) = v {
                self.index.entry(kind).or_default().extend(v);
            }
        }
    }

    /// Reads documents of version 2.
    fn old(&mut self, path: &str, data: &str) {
        let folder = path.rsplit_once('/').map_or("", |(f, _)| stem(f)).to_owned();
        let mut kind = Kind::Other;
        let mut raw: Option<Raw> = None;
        let mut bad = 0;
        for line in data.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let board = !matches!(kind, Kind::Sheet | Kind::Symbol);
            let Some(mut r) = from_list(line, board) else {
                bad += 1;
                continue;
            };
            if r.kind == "DOCTYPE" {
                self.keep(kind, raw.take());
                kind = match r.id.as_str() {
                    "SCH" => Kind::Sheet,
                    word => Kind::of(word),
                };
                let id = stem(path).to_owned();
                let document = Document { id, up: true, ..Document::default() };
                raw = Some(Raw { document, folder: folder.clone() });
                continue;
            }
            let Some(raw) = &mut raw else { continue };
            if r.kind == "HEAD"
                && let Ok(Value::Array(mut all)) = serde_json::from_str(line)
                && let Some(Value::Object(about)) = all.get_mut(1).map(Value::take)
            {
                raw.document.info = about;
                continue;
            }
            r.values.retain(|_, v| !v.is_null());
            raw.document.rows.push(r);
        }
        self.keep(kind, raw);
        if bad > 0 {
            self.broken.push(format!("{path} ({bad} lines)"));
        }
    }

    fn keep(&mut self, kind: Kind, raw: Option<Raw>) {
        if let Some(mut raw) = raw {
            put_styles(&mut raw.document.rows);
            self.raw.push((kind, raw));
        }
    }

    /// Reads documents of version 3. A line can replace one before it.
    fn new_version(&mut self, path: &str, data: &str) {
        #[derive(Default)]
        struct Open {
            raw: Raw,
            known: HashMap<(String, String), (usize, i64)>,
            live: Vec<bool>,
        }
        let mut all: Vec<(Kind, Open)> = Vec::new();
        let mut by_id: HashMap<(Kind, String), usize> = HashMap::new();
        let mut open: Option<usize> = None;
        let mut bad = 0;
        for line in data.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let Some(row::Pair { row, ticket, live }) = from_pair(line) else {
                bad += 1;
                continue;
            };
            if row.kind == "DOCHEAD" {
                let kind = Kind::of(&row.text("docType"));
                let id = row.text("uuid").into_owned();
                let id = if id.is_empty() { stem(path).to_owned() } else { id };
                open = Some(*by_id.entry((kind, id.clone())).or_insert_with(|| {
                    let document = Document { id, ..Document::default() };
                    let raw = Raw { document, folder: String::new() };
                    all.push((kind, Open { raw, ..Open::default() }));
                    all.len() - 1
                }));
                continue;
            }
            if row.kind == "ELE_PLACEHOLDER" {
                continue;
            }
            let Some((_, o)) = open.map(|i| &mut all[i]) else { continue };
            if row.kind == "META" {
                if live {
                    o.raw.document.info = row.values;
                }
                continue;
            }
            let rows = &mut o.raw.document.rows;
            // Only what has an id can be replaced.
            let key = (row.kind.clone(), row.id.clone());
            match o.known.get_mut(&key).filter(|_| !row.id.is_empty()) {
                Some((at, old)) => {
                    if ticket >= *old {
                        *old = ticket;
                        o.live[*at] = live;
                        rows[*at] = row;
                    }
                }
                None => {
                    o.known.insert(key, (rows.len(), ticket));
                    o.live.push(live);
                    rows.push(row);
                }
            }
        }
        for (kind, Open { mut raw, live, .. }) in all {
            let mut live = live.into_iter();
            raw.document.rows.retain(|_| live.next().unwrap_or(false));
            self.raw.push((kind, raw));
        }
        if bad > 0 {
            self.broken.push(format!("{path} ({bad} lines)"));
        }
    }

    /// What the list says about a document.
    fn entry(&self, kind: &str, id: &str) -> Option<&Value> {
        self.index.get(kind)?.get(id)
    }

    fn finish(mut self) -> Archive {
        let mut out = Archive { title: std::mem::take(&mut self.title), ..Archive::default() };
        out.broken = std::mem::take(&mut self.broken);
        let mut sheets: Vec<(String, f64, Document)> = Vec::new();
        let mut poured: Vec<(String, Vec<Row>)> = Vec::new();
        let mut halves: Vec<(String, String, bool)> = Vec::new();
        for (kind, Raw { mut document, folder }) in std::mem::take(&mut self.raw) {
            document.title = document.says("title").into_owned();
            document.description = document.says("description").into_owned();
            match kind {
                Kind::Symbol => {
                    self.name(&mut document, "symbols", "Symbol");
                    out.symbols.insert(document.id.clone(), document);
                }
                Kind::Footprint => {
                    self.name(&mut document, "footprints", "Footprint");
                    out.footprints.insert(document.id.clone(), document);
                }
                Kind::Board => {
                    if let Some(name) = self.entry("pcbs", &document.id) {
                        document.title = text(name).into_owned();
                    }
                    let pair = document.says("board").into_owned();
                    halves.push((pair, document.id.clone(), true));
                    if document.title.is_empty() {
                        document.title.clone_from(&document.id);
                    }
                    document.up = true;
                    out.boards.push(document);
                }
                Kind::Device => {
                    let values = document.info.get("attributes").map(values).unwrap_or_default();
                    let Document { id, title, description, .. } = document;
                    out.devices.insert(id, Device { title, description, values });
                }
                Kind::Schematic => {
                    let pair = document.says("board").into_owned();
                    halves.push((pair, document.id.clone(), false));
                    let Document { id, title, .. } = document;
                    out.schematics.push(Sheets { id, title, sheets: Vec::new() });
                }
                Kind::Sheet => {
                    let of = document.says("schematic").into_owned();
                    let of = if of.is_empty() { folder } else { of };
                    let order = document.about("zIndex").unwrap_or(0.0);
                    sheets.push((of, order, document));
                }
                Kind::Pair => {
                    let Document { id, title, .. } = document;
                    out.pairs.push(Pair { title, schematic: id.clone(), board: id });
                }
                Kind::Blob => {
                    for r in document.rows.into_iter().filter(|r| r.kind == "BLOB") {
                        let content = r.text("content").into_owned();
                        out.blobs.insert(r.id, content);
                    }
                }
                Kind::Poured | Kind::Letters => {
                    // The name of the file is that of the board, and of something on it.
                    let name = String::from_utf8(base64(&document.id)).unwrap_or_default();
                    let (board, pour) = name.split_once('_').unwrap_or((&name, ""));
                    for r in document.rows.iter_mut().filter(|r| r.kind == "POURED") {
                        let id = || Value::from(pour);
                        r.values.entry("pourId".to_owned()).or_insert_with(id);
                    }
                    poured.push((board.to_owned(), document.rows));
                }
                Kind::Other => {}
            }
        }
        for (board, rows) in poured {
            let only = out.boards.len() == 1;
            let own = out.boards.iter_mut().find(|b| b.id == board || only);
            if let Some(b) = own {
                b.rows.extend(rows);
            }
        }
        // Both name the pair in version 3. In version 2 the pair names them.
        out.pairs.retain_mut(|p| {
            let half = |board: bool| {
                let own = halves.iter().find(|(pair, _, b)| *pair == p.schematic && *b == board);
                own.map(|(_, id, _)| id.clone()).unwrap_or_default()
            };
            (p.schematic, p.board) = (half(false), half(true));
            !(p.schematic.is_empty() && p.board.is_empty())
        });
        for (title, b) in self.index.get("boards").into_iter().flatten() {
            let part = |k: &str| b.get(k).map(text).unwrap_or_default().into_owned();
            out.pairs.push(Pair {
                title: title.clone(),
                schematic: part("schematic"),
                board: part("pcb"),
            });
        }
        for (id, d) in self.index.get("devices").into_iter().flatten() {
            let part = |k: &str| d.get(k).map(text).unwrap_or_default().into_owned();
            let title = [part("display_title"), part("title")].into_iter().find(|t| !t.is_empty());
            let values = d.get("attributes").map(values).unwrap_or_default();
            let known = out.devices.entry(id.clone()).or_default();
            if known.values.is_empty() {
                known.values = values;
            }
            if known.title.is_empty() {
                known.title = title.unwrap_or_default();
            }
            if known.description.is_empty() {
                known.description = part("description");
            }
        }
        self.sort_sheets(&mut out, sheets);
        out
    }

    /// Gives a symbol or a footprint its name.
    fn name(&self, d: &mut Document, list: &str, own: &str) {
        if let Some(Value::Object(e)) = self.entry(list, &d.id) {
            let part = |k: &str| e.get(k).map(text).filter(|t| !t.is_empty());
            let title = part("display_title").or(part("title"));
            d.title = title.map_or(std::mem::take(&mut d.title), Cow::into_owned);
            let about = part("description").or(part("desc"));
            d.description = about.map_or(std::mem::take(&mut d.description), Cow::into_owned);
            // The kind of a symbol.
            if let Some(v) = e.get("type").or(e.get("docType")) {
                d.info.entry("docType".to_owned()).or_insert_with(|| v.clone());
            }
        }
        if d.title.is_empty() {
            let own = d.all("ATTR").find(|r| r.text("key") == own && r.text("parentId").is_empty());
            let own = own.map(|r| r.text("value").into_owned()).filter(|t| !t.is_empty());
            d.title = own.unwrap_or_else(|| d.id.clone());
        }
    }

    /// Puts the sheets into their schematics, in their order.
    fn sort_sheets(&self, out: &mut Archive, mut sheets: Vec<(String, f64, Document)>) {
        for (id, s) in self.index.get("schematics").into_iter().flatten() {
            let title = s.get("name").map(text).unwrap_or_default().into_owned();
            let list = s.get("sheets").and_then(Value::as_array);
            let mut one = Sheets { id: id.clone(), title, sheets: Vec::new() };
            for sheet in list.into_iter().flatten() {
                let part = |k: &str| sheet.get(k).map(text).unwrap_or_default();
                let at = sheets.iter().position(|(of, _, d)| of == id && d.id == part("id"));
                if let Some(at) = at {
                    let (.., mut d) = sheets.remove(at);
                    d.title = part("name").into_owned();
                    one.sheets.push(d);
                }
            }
            out.schematics.push(one);
        }
        sheets.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (of, _, mut d) in sheets {
            if d.title.is_empty() {
                d.title.clone_from(&d.id);
            }
            match out.schematics.iter_mut().find(|s| s.id == of) {
                Some(s) => s.sheets.push(d),
                None => {
                    let title = if of.is_empty() { d.title.clone() } else { String::new() };
                    out.schematics.push(Sheets { id: of, title, sheets: vec![d] });
                }
            }
        }
        out.schematics.retain(|s| !s.sheets.is_empty());
    }
}

/// Files that list what is in an archive. Those of version 3 end in a 2.
const LISTS: [&str; 4] = ["project", "device", "symbol", "footprint"];

/// Files in archives that have something to read.
const ENDINGS: [&str; 17] = [
    "json", "esch", "epcb", "esym", "efoo", "ecop", "efon", "eblob", "epru", "elibu", "epro",
    "epro2", "elibz", "elibz2", "esch2", "epcb2", "zip",
];

/// Names with their values. Those that are only for the program are left out.
pub fn values(v: &Value) -> Vec<(String, String)> {
    let all = v.as_object().into_iter().flatten();
    all.map(|(n, v)| (n.trim().to_owned(), text(v).into_owned())).collect()
}

/// Whether something is wanted, such as in the list of parts. It is if nobody says no.
pub fn wanted(value: &str) -> bool {
    value.is_empty() || yes(&Value::String(value.to_owned()))
}
