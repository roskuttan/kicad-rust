//! Libraries: symbols, footprints, and files that hold both.

use crate::Compound;
use crate::convert::convert;
use crate::document::{Document, inflate, models};
use crate::names;
use crate::props::Props;
use crate::reader::Reader;
use crate::records::*;
use crate::sheet::{SheetFile, library_symbol};
use ecad_import::{Level, Library, Report};
use std::collections::HashMap;

const SOURCE: &str = "Altium Designer";

/// Reads a library of symbols, of footprints or of both. `None` if the file is not one.
pub fn import_library(data: &[u8]) -> Option<Library> {
    let file = Compound::read(data)?;
    let mut out = Library { source: SOURCE.to_owned(), ..Library::default() };
    let packed: Vec<Compound> = ["SchLib", "PCBLib"]
        .iter()
        .flat_map(|folder| {
            file.list(folder).into_iter().map(move |name| format!("{folder}/{name}"))
        })
        .filter_map(|path| Compound::read(&unpack(file.stream(&path)?)?))
        .collect();
    let all = if packed.is_empty() { vec![file] } else { packed };
    let mut known = false;
    for file in &all {
        if let Some((header, symbols)) = SheetFile::library(file) {
            known = true;
            let symbols = symbols.iter().map(|s| library_symbol(s, &header, &mut out.report));
            out.symbols.extend(symbols);
        } else if let Some(doc) = footprints(file, &mut out.report) {
            known = true;
            let mut done = convert(&doc);
            out.report.append(done.report);
            done.board.footprints.iter_mut().for_each(|f| f.place_texts());
            out.add_footprints(done.board, done.models);
        }
    }
    known.then_some(out)
}

/// Files in an integrated library say in their first byte whether they are packed.
fn unpack(data: &[u8]) -> Option<Vec<u8>> {
    match data.split_first()? {
        (2, rest) => inflate(rest),
        (0, rest) => Some(rest.to_vec()),
        _ => None,
    }
}

/// All footprints of a library as if they were the parts of a board, one upon the other.
fn footprints(file: &Compound, report: &mut Report) -> Option<Document> {
    let mut d = Document { library: true, ..Document::default() };
    d.board = Props::parse(Reader::new(file.stream("Library/Data")?).part().bytes_left());
    d.models = models(|name| file.stream(&format!("Library/Models/{name}")));
    for folder in file.list("") {
        if folder == "Library" || file.stream(&format!("{folder}/Parameters")).is_none() {
            continue;
        }
        let Some(data) = file.stream(&format!("{folder}/Data")) else { continue };
        let about = |name: &str| {
            let stream = file.stream(&format!("{folder}/{name}")).unwrap_or_default();
            Props::parse(Reader::new(stream).part().bytes_left())
        };
        let mut r = Reader::new(data);
        let written = r.part().short_text();
        let about_it = about("Parameters");
        let name = match about_it.text("PATTERN").trim() {
            "" => written.trim().to_owned(),
            name => name.to_owned(),
        };
        let texts = about("WideStrings");
        let texts = |i: u32| Some(numbers_to_text(texts.get(&format!("ENCODEDTEXT{i}"))?));
        let places = d.add_primitives(&mut r, &texts);
        if !r.is_empty() || r.failed {
            let text = "Parts of the file are damaged and could not be read";
            report.item(Level::Lost, text, name.as_str());
        }
        let mut more = Reader::new(
            file.stream(&format!("{folder}/ExtendedPrimitiveInformation/Data")).unwrap_or_default(),
        );
        while !more.is_empty() {
            let p = Props::parse(more.part().bytes_left());
            let index = p.int("PRIMITIVEINDEX").and_then(|i| usize::try_from(i).ok());
            if let Some((kind, i)) = index.and_then(|i| places.get(i)) {
                d.extended.insert(((*kind).to_owned(), *i), p);
            }
        }
        d.components.push(Props::of([
            ("PATTERN", name.as_str()),
            ("SOURCEDESIGNATOR", name.as_str()),
            ("SOURCEDESCRIPTION", about_it.text("DESCRIPTION")),
            ("UNIQUEID", name.as_str()),
            ("NAMEON", "TRUE"),
            ("COMMENTON", "TRUE"),
        ]));
    }
    Some(d)
}

/// Letters by their numbers, as `46,68`.
fn numbers_to_text(s: &str) -> String {
    let units: Vec<u16> = s.split(',').filter_map(|n| n.trim().parse().ok()).collect();
    String::from_utf16_lossy(&units)
}

impl Document {
    /// Adds what is drawn in a footprint. Gives what each primitive is and its number among those
    /// of its kind.
    fn add_primitives(
        &mut self,
        r: &mut Reader,
        texts: &dyn Fn(u32) -> Option<String>,
    ) -> Vec<(&'static str, usize)> {
        let part = Some(self.components.len());
        let mut places = Vec::new();
        /// Puts a primitive into its list as a piece of this part.
        macro_rules! add {
            ($list:ident, $name:literal, $one:expr) => {{
                places.push(($name, self.$list.len()));
                if let Some(mut one) = $one {
                    one.head.component = part;
                    self.$list.push(one);
                }
            }};
        }
        let (mut named, mut said) = (false, false);
        while r.left() >= 5 {
            match r.u8() {
                kind::ARC => add!(arcs, "ARC", Arc::read(r)),
                kind::PAD => add!(pads, "PAD", Pad::read(r)),
                kind::VIA => add!(vias, "VIA", Via::read(r)),
                kind::TRACK => add!(tracks, "TRACK", Track::read(r)),
                kind::FILL => add!(fills, "FILL", FillRect::read(r)),
                kind::REGION => add!(regions, "REGION", Region::read(r, true)),
                kind::TEXT => {
                    let mut text = Text::read(r, texts);
                    if let Some(t) = &mut text {
                        // The first ones on the overlay are where parts show these.
                        let shown =
                            matches!(t.head.layer, layer::TOP_OVERLAY | layer::BOTTOM_OVERLAY);
                        let is = |s: &str| t.text.trim().eq_ignore_ascii_case(s) && shown;
                        t.is_designator = is(".Designator") && !std::mem::replace(&mut named, true);
                        t.is_comment = is(".Comment") && !std::mem::replace(&mut said, true);
                    }
                    add!(texts, "TEXT", text);
                }
                kind::BODY => {
                    places.push(("BODY", self.bodies.len()));
                    if let Some(mut body) = Body::read(r) {
                        body.component = part;
                        self.bodies.push(body);
                    }
                }
                _ => {
                    r.failed = true;
                    break;
                }
            }
        }
        places
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::{Pt, pt};
    use ecad_import::schematic::{PinKind, SymbolThing};
    use std::io::Write;

    fn part(content: &[u8]) -> Vec<u8> {
        [&(content.len() as u32).to_le_bytes(), content].concat()
    }

    fn record(text: &str) -> Vec<u8> {
        part(&[text.as_bytes(), &[0]].concat())
    }

    fn short(text: &str) -> Vec<u8> {
        [&[text.len() as u8], text.as_bytes()].concat()
    }

    fn deflated(data: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
        z.write_all(data).unwrap();
        z.finish().unwrap()
    }

    /// A resistor with one pin, which stands on half a step.
    fn symbols() -> Vec<u8> {
        let mut pin = 2i32.to_le_bytes().to_vec();
        pin.extend([0, 1, 0, 0, 0, 0, 0, 0]);
        pin.extend(short(""));
        pin.extend([0, 4, 0x38 | 2]);
        [20i16, -10, 5].iter().for_each(|v| pin.extend(v.to_le_bytes()));
        pin.extend(0i32.to_le_bytes());
        pin.extend(short("A"));
        pin.extend(short("1"));
        let mut data =
            record("|RECORD=1|LIBREFERENCE=Res|PARTCOUNT=2|LOCATION.X=900|LOCATION.Y=700");
        data.extend((pin.len() as u32 | 1 << 24).to_le_bytes());
        data.extend(pin);
        data.extend(record(
            "|RECORD=14|OWNERPARTID=1|LOCATION.X=-10|LOCATION.Y=-4|CORNER.X=10|CORNER.Y=4",
        ));
        // This one is still where it was on a sheet.
        data.extend(record("|RECORD=34|TEXT=R?|LOCATION.X=905|LOCATION.Y=710"));
        data.extend(record("|RECORD=41|NAME=Comment|TEXT=10k|LOCATION.X=0|LOCATION.Y=-10"));
        data.extend(record("|RECORD=44"));
        data.extend(record("|RECORD=45|OWNERINDEX=5|MODELNAME=Pad/One|MODELTYPE=PCBLIB"));
        let half: Vec<u8> = [0i32, 50_000, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut more = record("|HEADER=PinFrac|WEIGHT=1");
        more.extend(part(&[&[0xd0][..], &short("0"), &part(&deflated(&half))].concat()));
        let header =
            record("|HEADER=Protel for Windows - Schematic Library Editor Binary File Version 5.0");
        let all = [("FileHeader", header), ("Res/Data", data), ("Res/PinFrac", more)];
        Compound::new(all.map(|(n, d)| (n.to_owned(), d))).write().unwrap()
    }

    /// A footprint with one pad, and a line that leads from it.
    fn footprints() -> Vec<u8> {
        let mil = |v: i32| (v * 10_000).to_le_bytes();
        let head = |layer: u8| [&[layer, 4, 0][..], &[0xff; 10]].concat();
        let mut data = part(&short("Pad/One"));
        let mut pad = head(1);
        [0, 0].iter().for_each(|v| pad.extend(mil(*v)));
        [60, 40, 60, 40, 60, 40, 0].iter().for_each(|v| pad.extend(mil(*v)));
        pad.extend([2, 2, 2]);
        pad.extend(0f64.to_le_bytes());
        pad.resize(pad.len() + 60, 0);
        data.push(kind::PAD);
        data.extend(part(&short("1")));
        (0..3).for_each(|_| data.extend(part(&[])));
        data.extend(part(&pad));
        data.extend(part(&[]));
        let mut line = head(1);
        [0, 0, 200, 0, 20].iter().for_each(|v| line.extend(mil(*v)));
        line.resize(line.len() + 12, 0);
        data.push(kind::TRACK);
        data.extend(part(&line));
        let about = record("|PATTERN=Pad/One|DESCRIPTION=One pad");
        let all = [
            ("Library/Data", record("|KIND=Protel_Advanced_PCB_Library")),
            ("Pad One/Data", data),
            ("Pad One/Parameters", about),
        ];
        Compound::new(all.map(|(n, d)| (n.to_owned(), d))).write().unwrap()
    }

    fn check_symbols(library: &Library) {
        let s = &library.symbols[0];
        assert_eq!((library.symbols.len(), s.name.as_str(), s.units), (1, "Res", 1));
        let pins = s.items.iter().filter_map(|i| match &i.thing {
            SymbolThing::Pin(p) => Some((p.number.as_str(), p.name.as_str(), p.kind, p.at)),
            _ => None,
        });
        let at = pt(-7_620_000, -1_397_000);
        assert_eq!(pins.collect::<Vec<_>>(), [("1", "A", PinKind::Passive, at)]);
        let field = |n: &str| s.fields.iter().find(|f| f.name == n).unwrap();
        let reference = field("Reference");
        assert_eq!((reference.value.as_str(), reference.at), ("R", pt(1_270_000, -2_540_000)));
        assert_eq!((field("Value").value.as_str(), field("Value").at), ("10k", pt(0, 2_540_000)));
        assert_eq!(field("Footprint").value, "Pad_One");
    }

    fn check_footprints(library: &Library) {
        let all = &library.board.footprints;
        assert_eq!((all.len(), all[0].name.as_str()), (1, "Pad_One"));
        assert_eq!(all[0].description, "One pad");
        // The line is a piece of the pad.
        let pads: Vec<&str> = all[0].pads.iter().map(|p| p.number.as_str()).collect();
        assert_eq!((pads, all[0].drawings.len()), (vec!["1", "1"], 0));
        assert_eq!(all[0].pads[0].position, Pt::default());
        let texts = [&all[0].fields[0].text, &all[0].fields[1].text];
        assert!(texts[0].visible && texts[0].position.y < 0 && texts[1].position.y > 0);
    }

    #[test]
    fn each_kind_of_library() {
        let library = import_library(&symbols()).unwrap();
        check_symbols(&library);
        assert!(library.board.footprints.is_empty());
        let library = import_library(&footprints()).unwrap();
        check_footprints(&library);
        assert!(library.symbols.is_empty());
        assert_eq!(library.footprint_docs()[0].0, "Pad_One");

        let both = [
            ("SchLib/0.schlib".to_owned(), [&[2], deflated(&symbols()).as_slice()].concat()),
            ("PCBLib/0.pcblib".to_owned(), [&[0], footprints().as_slice()].concat()),
        ];
        let library = import_library(&Compound::new(both).write().unwrap()).unwrap();
        check_symbols(&library);
        check_footprints(&library);

        assert!(import_library(b"(kicad_symbol_lib)").is_none());
        assert!(import_library(&Compound::new([]).write().unwrap()).is_none());
    }
}
