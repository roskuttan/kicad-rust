//! The records of schematic sheets and symbol libraries, as the file has them.

use crate::Compound;
use crate::document::inflate;
use crate::props::Props;
use crate::reader::Reader;
use std::collections::HashMap;

/// Numbers of the kinds of records.
pub mod kind {
    pub const COMPONENT: i64 = 1;
    pub const PIN: i64 = 2;
    pub const IEEE_SYMBOL: i64 = 3;
    pub const LABEL: i64 = 4;
    pub const BEZIER: i64 = 5;
    pub const POLYLINE: i64 = 6;
    pub const POLYGON: i64 = 7;
    pub const ELLIPSE: i64 = 8;
    pub const PIE: i64 = 9;
    pub const ROUND_RECTANGLE: i64 = 10;
    pub const ELLIPTICAL_ARC: i64 = 11;
    pub const ARC: i64 = 12;
    pub const LINE: i64 = 13;
    pub const RECTANGLE: i64 = 14;
    pub const SHEET_SYMBOL: i64 = 15;
    pub const SHEET_ENTRY: i64 = 16;
    pub const POWER_PORT: i64 = 17;
    pub const PORT: i64 = 18;
    pub const NO_ERC: i64 = 22;
    pub const NET_LABEL: i64 = 25;
    pub const BUS: i64 = 26;
    pub const WIRE: i64 = 27;
    pub const TEXT_FRAME: i64 = 28;
    pub const JUNCTION: i64 = 29;
    pub const IMAGE: i64 = 30;
    pub const SHEET: i64 = 31;
    pub const SHEET_NAME: i64 = 32;
    pub const SHEET_FILE: i64 = 33;
    pub const DESIGNATOR: i64 = 34;
    pub const BUS_ENTRY: i64 = 37;
    pub const TEMPLATE: i64 = 39;
    pub const PARAMETER: i64 = 41;
    pub const PARAMETER_SET: i64 = 43;
    pub const IMPLEMENTATIONS: i64 = 44;
    pub const IMPLEMENTATION: i64 = 45;
    pub const NOTE: i64 = 209;
    pub const COMPILE_MASK: i64 = 211;
    pub const HARNESS_CONNECTOR: i64 = 215;
    pub const HARNESS_ENTRY: i64 = 216;
    pub const HARNESS_TYPE: i64 = 217;
    pub const HARNESS: i64 = 218;
    pub const BLANKET: i64 = 225;
    pub const HYPERLINK: i64 = 226;
}

#[derive(Clone, Debug, Default)]
pub struct Record {
    pub kind: i64,
    pub props: Props,
    /// The record it is a part of. Those that lie on the sheet itself have none.
    pub owner: Option<usize>,
}

/// A sheet, or one symbol of a library.
#[derive(Clone, Debug, Default)]
pub struct SheetFile {
    pub records: Vec<Record>,
    /// Pictures by the names of their files.
    pub images: HashMap<String, Vec<u8>>,
}

const ASCII: &[u8] = b"|HEADER=Protel for Windows - Schematic Capture Ascii File";

impl SheetFile {
    /// `None` if the file is not a schematic sheet.
    pub fn read(data: &[u8]) -> Option<SheetFile> {
        if data.starts_with(ASCII) {
            return Some(SheetFile::ascii(data));
        }
        let file = Compound::read(data)?;
        let mut sheet = SheetFile::default();
        let header = sheet.list(file.stream("FileHeader")?);
        if !header.text("HEADER").contains("Schematic Capture") {
            return None;
        }
        // Harnesses have a list of their own.
        sheet.list(file.stream("Additional").unwrap_or_default());
        sheet.images = images(file.stream("Storage").unwrap_or_default());
        Some(sheet)
    }

    /// The symbols of a library, and the record that is about all of it. `None` if the file is
    /// none.
    pub fn library(file: &Compound) -> Option<(Props, Vec<SheetFile>)> {
        let header = Props::parse(Reader::new(file.stream("FileHeader")?).part().bytes_left());
        if !header.text("HEADER").contains("Schematic Library") {
            return None;
        }
        let images = images(file.stream("Storage").unwrap_or_default());
        let symbol = |folder: &str| {
            let stream = |name: &str| file.stream(&format!("{folder}/{name}"));
            let mut symbol = SheetFile::symbol(stream("Data")?)?;
            // Pins store only whole steps by themselves.
            let mut pins: Vec<&mut Props> = symbol
                .records
                .iter_mut()
                .filter(|r| r.kind == kind::PIN)
                .map(|r| &mut r.props)
                .collect();
            for (pin, data) in packed(stream("PinFrac").unwrap_or_default()) {
                let mut r = Reader::new(&data);
                let Some(p) = pins.get_mut(pin) else { continue };
                for key in ["LOCATION.X_FRAC", "LOCATION.Y_FRAC", "PINLENGTH_FRAC"] {
                    p.set(key, r.i32());
                }
            }
            if symbol.of_kind(kind::IMAGE).next().is_some() {
                symbol.images.clone_from(&images);
            }
            Some(symbol)
        };
        let symbols = file.list("").into_iter().filter_map(symbol).collect();
        Some((header, symbols))
    }

    /// The records of one symbol. The first one is the part itself, which all others belong to
    /// unless they name another one.
    fn symbol(data: &[u8]) -> Option<SheetFile> {
        let mut out = SheetFile::default();
        let mut r = Reader::new(data);
        while !r.is_empty() {
            let (mark, mut part) = r.marked_part();
            let props = match mark {
                0 => Props::parse(part.bytes_left()),
                _ => packed_pin(&mut part)?,
            };
            let kind = props.int("RECORD").unwrap_or(-1);
            let owner = props.int("OWNERINDEX").and_then(|o| usize::try_from(o).ok()).unwrap_or(0);
            let owner = (!out.records.is_empty()).then_some(owner);
            out.records.push(Record { kind, props, owner });
        }
        (out.records.first()?.kind == kind::COMPONENT).then_some(out)
    }

    /// Adds the records of a stream and returns its first one, which is about the stream itself.
    fn list(&mut self, data: &[u8]) -> Props {
        let mut r = Reader::new(data);
        let header = Props::parse(r.part().bytes_left());
        let first = self.records.len();
        while !r.is_empty() {
            self.add(first, Props::parse(r.part().bytes_left()));
        }
        header
    }

    fn add(&mut self, first: usize, props: Props) {
        let kind = props.int("RECORD").unwrap_or(-1);
        let owner = props.int("OWNERINDEX").unwrap_or(0);
        // Record 0 of a sheet is the sheet.
        let has_one = if first == 0 { owner > 0 } else { props.yes("OWNERINDEXADDITIONALLIST") };
        let owner = usize::try_from(owner).ok().filter(|_| has_one).map(|o| first + o);
        self.records.push(Record { kind, props, owner });
    }

    fn ascii(data: &[u8]) -> SheetFile {
        let mut sheet = SheetFile::default();
        let mut line: Vec<u8> = Vec::new();
        let mut first = 0;
        for part in data.split(|b| *b == b'\n') {
            let part = part.strip_suffix(b"\r").unwrap_or(part);
            // The rest of the record is on the next line.
            if let Some(part) = part.strip_suffix(b"|>") {
                line.extend(part);
                continue;
            }
            line.extend(part);
            let props = Props::parse(&std::mem::take(&mut line));
            if props.has("BINARY") {
                let hex = props.text("DATA").as_bytes();
                let digit = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
                let packed: Vec<u8> =
                    hex.as_chunks().0.iter().map(|[a, b]| digit(*a) << 4 | digit(*b)).collect();
                if let Some(data) = inflate(&packed) {
                    sheet.images.insert(props.text("NAME").to_owned(), data);
                }
            } else if props.has("HEADER") {
                first = sheet.records.len();
            } else if !props.is_empty() {
                sheet.add(first, props);
            }
        }
        sheet
    }

    pub fn owner(&self, record: &Record) -> Option<&Record> {
        self.records.get(record.owner?)
    }

    /// All parts of a record, with their numbers.
    pub fn parts(&self, owner: usize) -> impl Iterator<Item = (usize, &Record)> {
        self.all(move |r| r.owner == Some(owner))
    }

    pub fn all(&self, fits: impl Fn(&Record) -> bool) -> impl Iterator<Item = (usize, &Record)> {
        self.records.iter().enumerate().filter(move |(_, r)| fits(r))
    }

    pub fn of_kind(&self, kind: i64) -> impl Iterator<Item = (usize, &Record)> {
        self.all(move |r| r.kind == kind)
    }
}

/// A pin of a symbol in a library, which is not written as text.
fn packed_pin(r: &mut Reader) -> Option<Props> {
    let mut p = Props::default();
    p.set("RECORD", r.i32());
    r.skip(1);
    p.set("OWNERPARTID", r.i16());
    for key in [
        "OWNERPARTDISPLAYMODE",
        "SYMBOL_INNEREDGE",
        "SYMBOL_OUTEREDGE",
        "SYMBOL_INNER",
        "SYMBOL_OUTER",
    ] {
        p.set(key, r.u8());
    }
    p.set("DESCRIPTION", r.short_text());
    r.skip(1);
    p.set("ELECTRICAL", r.u8());
    p.set("PINCONGLOMERATE", r.u8());
    for key in ["PINLENGTH", "LOCATION.X", "LOCATION.Y"] {
        p.set(key, r.i16());
    }
    p.set("COLOR", r.i32());
    for key in ["NAME", "DESIGNATOR"] {
        p.set(key, r.short_text());
    }
    (!r.failed).then_some(p)
}

/// More about the pins of a symbol: the number of each and its data.
fn packed(data: &[u8]) -> Vec<(usize, Vec<u8>)> {
    let mut r = Reader::new(data);
    // What the stream is and how much it has.
    r.part();
    let mut all = Vec::new();
    while !r.is_empty() {
        let mut one = r.part();
        one.skip(1);
        let pin = one.short_text().trim().parse();
        let content = one.part().bytes_left();
        if let (Ok(pin), Some(data)) = (pin, inflate(content)) {
            all.push((pin, data));
        }
    }
    all
}

/// Packed files with their names.
pub fn images(data: &[u8]) -> HashMap<String, Vec<u8>> {
    let mut r = Reader::new(data);
    r.part();
    let mut all = HashMap::new();
    while !r.is_empty() {
        r.skip(5);
        let name = r.short_text();
        let content = r.part().bytes_left();
        if let Some(data) = inflate(content) {
            all.insert(name, data);
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(records: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for r in records {
            out.extend((r.len() as u32 + 1).to_le_bytes());
            out.extend(r.as_bytes());
            out.push(0);
        }
        out
    }

    #[test]
    fn owners() {
        let main = stream(&[
            "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0",
            "|RECORD=31",
            "|RECORD=1",
            "|RECORD=2|OWNERINDEX=1",
            "|RECORD=4",
        ]);
        let more = stream(&["|HEADER=x", "|RECORD=215", "|RECORD=216|OwnerIndexAdditionalList=T"]);
        let file = Compound::new([("FileHeader".into(), main), ("Additional".into(), more)]);
        let sheet = SheetFile::read(&file.write().unwrap()).unwrap();
        let owners: Vec<_> = sheet.records.iter().map(|r| r.owner).collect();
        assert_eq!(owners, [None, None, Some(1), None, None, Some(4)]);
    }

    #[test]
    fn text_files() {
        let text = b"|HEADER=Protel for Windows - Schematic Capture Ascii File Version 5.0\r\n\
            |RECORD=31\r\n|RECORD=4|OWNERINDEX=-1|TEXT=a|>\r\n|X=3\r\n";
        let sheet = SheetFile::read(text).unwrap();
        assert_eq!(sheet.records.len(), 2);
        assert_eq!(sheet.records[1].props.int("X"), Some(3));
        assert!(SheetFile::read(b"(kicad_sch)").is_none());
    }
}
