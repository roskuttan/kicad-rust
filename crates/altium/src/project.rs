//! Puts what is in the files of a design together.

use crate::convert::{Called, Converted, convert, design_rules};
use crate::linked::Links;
use crate::listing::Listing;
use crate::names::file_of;
use crate::props::Props;
use crate::sheet::{self, Harnesses, Named, SheetFile, stem};
use crate::{Compound, Dialect, Document};
use ecad_import::board::Footprint;
use ecad_import::schematic::{PinKind, Schematic, SymbolItem, SymbolThing};
use ecad_import::{Import, Level, PageNames, Report, Severity, join};
use ecad_project::bus::is_bus;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Gives the content of a file by its path as another file of the design writes it.
pub type Files<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// What a file of a design is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Kind {
    Project,
    Board,
    Sheet,
}

/// The endings of boards in lower case.
const BOARDS: [&str; 4] = ["pcbdoc", "cmpcbdoc", "cspcbdoc", "swpcbdoc"];

/// What a file is, and the files that an import of it brings along, as they are written there.
/// `None` if it is no design.
pub fn look(data: &[u8]) -> Option<(Kind, Vec<String>)> {
    if let Some(listing) = Listing::read(data) {
        let files = listing.files(&["schdoc"]).chain(listing.files(&BOARDS));
        return Some((Kind::Project, files.map(str::to_owned).collect()));
    }
    if let Some(sheet) = SheetFile::read(data) {
        return Some((Kind::Sheet, sheet::sub_sheets(&sheet).into_iter().flatten().collect()));
    }
    let components = Document::components(&Compound::read(data)?)?;
    let files = tops(&components).into_iter().map(|t| format!("{t}.SchDoc")).collect();
    Some((Kind::Board, files))
}

/// The sheets that the parts of a board come from, without those below them.
fn tops(components: &[Props]) -> Vec<String> {
    let mut known = HashSet::new();
    let top = |c: &Props| {
        let path = c.text("SOURCEHIERARCHICALPATH");
        path.split('\\').next().unwrap_or_default().to_owned()
    };
    let tops = components.iter().map(top);
    tops.filter(|t| !t.is_empty() && known.insert(t.to_lowercase())).collect()
}

/// The files of a design, read but not yet turned into anything.
#[derive(Clone, Default)]
struct Source {
    listing: Listing,
    sheets: Vec<Named>,
    types: Harnesses,
    board: Option<Document>,
    /// The program that wrote it.
    program: String,
    /// There is a list with designators that only the board has.
    renamed: bool,
}

const PROGRAM: &str = "Altium Designer";

/// The files a project names, as they are written there. `None` if this is not a project.
pub fn project_files(data: &[u8]) -> Option<Vec<String>> {
    Some(Listing::read(data)?.documents)
}

/// Everything a project file names. `None` if this is not one.
pub fn import_project(name: &str, data: &[u8], files: Files) -> Option<Import> {
    let mut report = Report::default();
    let listing = Listing::read(data)?;
    let mut s = Source { program: PROGRAM.to_owned(), ..Source::default() };
    let missing = "Files of the project that are not there or cannot be read";
    let mut names = HashSet::new();
    for path in listing.files(&["schdoc"]) {
        // Sheets are known by the names of their files.
        let name = stem(file_of(path)).to_owned();
        match files(path).and_then(|d| SheetFile::read(&d)) {
            Some(file) if names.insert(name.to_lowercase()) => s.sheets.push(Named { name, file }),
            Some(_) => {}
            None => report.item(Level::Lost, missing, path),
        }
    }
    // Boxes name files without the folder of their sheet.
    let folders: BTreeSet<&str> = listing
        .files(&["schdoc"])
        .map(|f| &f[..f.len() - file_of(f).len()])
        .filter(|folder| !folder.is_empty())
        .collect();
    let near = |path: &str| {
        files(path).or_else(|| folders.iter().find_map(|f| files(&format!("{f}{path}"))))
    };
    s.sheets = with_sub_sheets(s.sheets, &near);
    let mut boards = Vec::new();
    for path in listing.files(&BOARDS) {
        let data = files(path).and_then(|d| Compound::read(&d));
        match data.and_then(|c| Document::read(&c)) {
            Some(board) => {
                let file = file_of(path);
                boards.push((file.rsplit_once('.').map_or(file, |(name, _)| name), board));
            }
            None => report.item(Level::Lost, missing, path),
        }
    }
    // The one that is called like the project is the first.
    boards.sort_by_key(|(own, _)| !own.eq_ignore_ascii_case(name));
    let boards: Vec<(String, _)> = boards.into_iter().map(|(n, b)| (n.to_owned(), b)).collect();
    for path in listing.files(&["harness"]) {
        match files(path) {
            Some(data) => s.types.read(&String::from_utf8_lossy(&data)),
            None => report.item(Level::Lost, missing, path),
        }
    }
    s.renamed = files(&format!("{name}.Annotation")).is_some();
    let known = ["schdoc", "pcbdoc", "cmpcbdoc", "cspcbdoc", "swpcbdoc", "harness", "annotation"];
    for path in &listing.documents {
        let ending = path.rsplit_once('.').map_or("", |(_, e)| e).to_lowercase();
        if !known.contains(&ending.as_str()) {
            let text =
                "Files of the project that are for the other program only, or not brought over yet";
            report.item(Level::Info, text, file_of(path));
        }
    }
    s.listing = listing;
    let mut boards = boards.into_iter();
    let main = s.clone().with_board(boards.next().map(|(_, b)| b));
    let mut out = main.into_import(name, report);
    let mut names = PageNames::default();
    names.take(name);
    // The schematic belongs to every board.
    out.more.extend(boards.map(|(own, board)| {
        s.clone().with_board(Some(board)).into_import(&names.take(&own), Report::default())
    }));
    Some(out)
}

/// A schematic sheet with all sheets below it. `None` if the file is not one.
pub fn import_sheet(name: &str, data: &[u8], files: Files) -> Option<Import> {
    let first = Named { name: name.to_owned(), file: SheetFile::read(data)? };
    let sheets = with_sub_sheets(vec![first], files);
    let s = Source { sheets, program: PROGRAM.to_owned(), ..Source::default() };
    Some(s.into_import(name, Report::default()))
}

/// A board, with the sheets its parts come from if they are there. `None` if the file is not one.
pub fn import_board(name: &str, file: &Compound, files: Files) -> Option<Import> {
    let (doc, dialect) = Document::read(file)?;
    let sheet = |name: String| {
        let file = files(&format!("{name}.SchDoc")).and_then(|d| SheetFile::read(&d))?;
        Some(Named { name, file })
    };
    let sheets = tops(&doc.components).into_iter().filter_map(sheet).collect();
    let sheets = with_sub_sheets(sheets, files);
    let program = dialect.name().to_owned();
    let s = Source { sheets, board: Some(doc), program, ..Source::default() };
    Some(s.into_import(name, Report::default()))
}

/// Adds the sheets that boxes on the others lead to.
fn with_sub_sheets(mut sheets: Vec<Named>, files: Files) -> Vec<Named> {
    let mut known: HashSet<String> = sheets.iter().map(|s| s.name.to_lowercase()).collect();
    let mut next = 0;
    while next < sheets.len() {
        for path in sheet::sub_sheets(&sheets[next].file).into_iter().flatten() {
            let name = stem(file_of(&path));
            if !known.insert(name.to_lowercase()) {
                continue;
            }
            let data = files(&path).or_else(|| files(&format!("{path}.SchDoc")));
            if let Some(file) = data.and_then(|d| SheetFile::read(&d)) {
                sheets.push(Named { name: name.to_owned(), file });
            }
        }
        next += 1;
    }
    sheets
}

impl Source {
    fn with_board(self, board: Option<(Document, Dialect)>) -> Source {
        let Some((doc, dialect)) = board else { return self };
        Source { board: Some(doc), program: dialect.name().to_owned(), ..self }
    }

    fn into_import(self, name: &str, mut report: Report) -> Import {
        let mut out =
            Import { name: name.to_owned(), source: self.program.clone(), ..Import::default() };
        let values = &self.listing.values;
        let mut variables: BTreeMap<String, String> = BTreeMap::new();
        let mut groups = HashSet::new();
        if !self.sheets.is_empty() {
            let mode = self.listing.mode;
            let drawn = sheet::draw(&self.sheets, mode, values, self.types.clone(), &mut report);
            out.schematic_severities = schematic_severities(&drawn.schematic, &mut report);
            out.schematic = Some(drawn.schematic);
            variables = drawn.variables;
            groups = drawn.groups;
        }
        let mut converted = self.board.as_ref().map(|doc| board(name, doc));
        let mut places = Vec::new();
        if let Some(s) = &mut out.schematic {
            let links = Links::of(s, &groups);
            let mut parts: &[Footprint] = &[];
            if let Some(c) = &converted {
                parts = &c.board.footprints;
                places = links.places(s, &c.links, parts);
            }
            links.name_parts(s, &places, parts, self.renamed, &self.listing.channels);
            links.add_variants(s, &self.listing.variants, &mut report);
            links.name_footprints(s, &places, parts);
        }
        if let (Some(doc), Some(c)) = (&self.board, &mut converted) {
            report.append(std::mem::take(&mut c.report));
            self.add_board(&mut out, doc, c, &places, &mut variables, &mut report);
        }
        out.variables = variables.into_iter().collect();
        out.report = report;
        out
    }

    fn add_board(
        &self,
        out: &mut Import,
        doc: &Document,
        c: &mut Converted,
        places: &[Option<ecad_import::Place>],
        variables: &mut BTreeMap<String, String>,
        report: &mut Report,
    ) {
        // Altium shows the name itself where the project does not know the value.
        for v in &c.variables {
            let upper = v.to_uppercase();
            if let Some(value) = self.listing.values.get(&upper) {
                variables.insert(upper, value.clone());
            } else if !variables.get(&upper).is_some_and(|v| !v.is_empty()) {
                let text = "Texts on the board name values the project does not have. They can be set in the project's text variables";
                report.item(Level::Changed, text, v.as_str());
                variables.insert(upper, format!(".{v}"));
            }
        }
        let variants = std::mem::take(&mut c.variants);
        let mut part_classes = Vec::new();
        out.variables = variables.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        if let Some(s) = &out.schematic {
            // The schematic only knows what is drawn in it, so classes go to the project.
            let mut classes: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (i, f) in c.board.footprints.iter().enumerate() {
                f.classes.iter().for_each(|c| classes.entry(c.clone()).or_default().push(i));
            }
            match out.circuit() {
                Ok(circuit) => {
                    let joined = join(&circuit, s, &mut c.board, places, report);
                    c.new_nets = joined.nets;
                    let name = |i: usize| c.board.footprints[i].reference().to_owned();
                    let named =
                        |(c, all): (String, Vec<usize>)| (c, all.into_iter().map(name).collect());
                    part_classes = classes.into_iter().map(named).collect();
                }
                Err(e) => {
                    let text = "The board and the schematic could not be compared";
                    report.item(Level::Lost, text, e);
                }
            }
        }
        let net = |n: &str| match c.net_names.iter().position(|m| m.eq_ignore_ascii_case(n)) {
            Some(i) => c.board.nets[c.new_nets.get(i).copied().unwrap_or(i)].clone(),
            None => crate::names::net(n),
        };
        let called =
            Called { classes: &c.classes, layers: &c.layers, net: &net, variants: &variants };
        out.rules = design_rules(doc, &c.rules, called, report);
        out.rules.part_classes = part_classes;
        out.board = Some(std::mem::take(&mut c.board));
        out.models = std::mem::take(&mut c.models).into_files();
        // Altium looks at the bodies of parts instead.
        out.severities = vec![("courtyards_overlap".to_owned(), Severity::Warning)];
    }
}

/// A board by itself, made ready for a project called `name`.
fn board(name: &str, doc: &Document) -> Converted {
    let mut c = convert(doc);
    c.board.footprints.iter_mut().for_each(|f| name.clone_into(&mut f.library));
    for name in c.board.repair_courtyards() {
        let text = "Lines in courtyards that enclose nothing moved to the fabrication layer";
        c.report.item(Level::Info, text, name);
    }
    c.board.allow_mask_bridges();
    c.variants = c.board.name_variants();
    c.board.center_on_page();
    c
}

/// Checks that Altium has no data for.
fn schematic_severities(s: &Schematic, report: &mut Report) -> Vec<(String, Severity)> {
    let supply =
        |i: &SymbolItem| matches!(&i.thing, SymbolThing::Pin(p) if p.kind == PinKind::PowerIn);
    let mut out = Vec::new();
    if s.symbols.iter().any(|s| s.items.iter().any(supply)) {
        let text = "Altium does not tell pins that give power from those that take it, so the check for power inputs without a supply is off";
        report.add(Level::Info, text);
        out.push(("power_pin_not_driven".to_owned(), Severity::Ignore));
    }
    let pins = s.pages.iter().flat_map(|p| &p.sheets).flat_map(|s| &s.pins);
    if pins.into_iter().any(|p| is_bus(&p.name)) {
        let text = "Altium connects the nets of buses by their order, so the check for buses that share no names is off";
        report.add(Level::Info, text);
        out.push(("bus_to_bus_conflict".to_owned(), Severity::Ignore));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::PartLink;
    use ecad_geom::pt;
    use ecad_import::board::{Board, Field, LayerSet, Pad, Text};

    const HEAD: &str = "|HEADER=Protel for Windows - Schematic Capture Ascii File Version 5.0\n\
        |RECORD=31|SHEETSTYLE=5\n";

    /// A part whose pins end at these places.
    fn part(name: &str, id: &str, pins: &[(i32, i32)]) -> String {
        let mut out = format!(
            "|RECORD=1|LIBREFERENCE=Any|PARTCOUNT=2|CURRENTPARTID=1|UNIQUEID={id}\n\
             |RECORD=34|OWNERINDEX=1|TEXT={name}\n"
        );
        for (i, (x, y)) in pins.iter().enumerate() {
            out += &format!(
                "|RECORD=2|OWNERINDEX=1|OWNERPARTID=1|PINCONGLOMERATE=24|PINLENGTH=10|\
                 LOCATION.X={}|LOCATION.Y={y}|DESIGNATOR={}|ELECTRICAL=4\n",
                x - 10,
                i + 1
            );
        }
        out
    }

    fn wire(a: (i32, i32), b: (i32, i32)) -> String {
        format!("|RECORD=27|LOCATIONCOUNT=2|X1={}|Y1={}|X2={}|Y2={}\n", a.0, a.1, b.0, b.1)
    }

    fn label((x, y): (i32, i32), text: &str) -> String {
        format!("|RECORD=25|LOCATION.X={x}|LOCATION.Y={y}|TEXT={text}\n")
    }

    /// A connector, and a sheet with a resistor that is there twice.
    fn channels() -> Source {
        // Owners are given by the numbers of records, so the parts come first.
        let mut top = HEAD.to_owned() + &part("J1", "CONN", &[(100, 380), (100, 370), (100, 300)]);
        top += "|RECORD=15|LOCATION.X=300|LOCATION.Y=400|XSIZE=100|YSIZE=200|UNIQUEID=BOX\n\
            |RECORD=16|OWNERINDEX=6|NAME=Repeat(OUT)|DISTANCEFROMTOP=2|IOTYPE=1\n\
            |RECORD=16|OWNERINDEX=6|NAME=COM|DISTANCEFROMTOP=10|IOTYPE=2\n\
            |RECORD=32|OWNERINDEX=6|TEXT=Repeat(CH,1,2)\n\
            |RECORD=33|OWNERINDEX=6|TEXT=Below.SchDoc\n\
            |RECORD=26|LOCATIONCOUNT=2|X1=300|Y1=380|X2=200|Y2=380\n";
        top += &label((220, 380), "SIG[1..2]");
        for (i, y) in [380, 370].into_iter().enumerate() {
            top += &(wire((100, y), (150, y)) + &label((110, y), &format!("SIG{}", i + 1)));
        }
        top += &(wire((100, 300), (300, 300)) + &label((110, 300), "COMMON"));
        let mut below = HEAD.to_owned() + &part("R1", "PART", &[(200, 200), (200, 100)]);
        for (y, name) in [(200, "OUT"), (100, "COM")] {
            below += &wire((200, y), (300, y));
            below += &format!("|RECORD=18|LOCATION.X=300|LOCATION.Y={y}|WIDTH=50|NAME={name}\n");
        }
        let sheet = |name: &str, text: String| Named {
            name: name.to_owned(),
            file: SheetFile::read(text.as_bytes()).unwrap(),
        };
        let sheets = vec![sheet("Top", top), sheet("Below", below)];
        Source { sheets, ..Source::default() }
    }

    fn nets(import: &Import) -> Vec<String> {
        let mut out = Vec::new();
        for c in import.circuit().unwrap().components {
            for t in c.terminals {
                out.push(format!("{}.{} {}", c.reference, t.number, t.net));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn repeated_sheets() {
        let design = channels().into_import("a", Report::default());
        assert_eq!(
            nets(&design),
            [
                "J1.1 /SIG1",
                "J1.2 /SIG2",
                "J1.3 /COMMON",
                "R1_CH1.1 /SIG1",
                "R1_CH1.2 /COMMON",
                "R1_CH2.1 /SIG2",
                "R1_CH2.2 /COMMON",
            ]
        );
    }

    #[test]
    fn parts_and_nets_of_a_board() {
        let source = channels();
        let mut report = Report::default();
        let drawn = sheet::draw(
            &source.sheets,
            Default::default(),
            &BTreeMap::new(),
            source.types,
            &mut report,
        );
        let mut schematic = drawn.schematic;
        let layers = LayerSet::of(&[ecad_import::board::Layer::F_CU]);
        let pad = |number: usize, net| Pad {
            net,
            ..Pad::smd(number.to_string(), pt(0, 0), pt(500_000, 500_000), layers)
        };
        let part = |name: &str, nets: &[usize]| Footprint {
            library: "a".to_owned(),
            name: "Any".to_owned(),
            fields: vec![Field { name: "Reference".to_owned(), text: Text::hidden(name, false) }],
            pads: nets.iter().enumerate().map(|(i, n)| pad(i + 1, *n)).collect(),
            ..Footprint::default()
        };
        let mut board = Board {
            nets: ["", "SIG1", "NetR2_1", "COMMON", "LEFT"].map(str::to_owned).to_vec(),
            footprints: vec![part("R2", &[2, 3]), part("J1", &[1, 2, 0]), part("X", &[4])],
            ..Board::default()
        };
        let link = |path: &str, id: &str| PartLink { path: path.to_owned(), id: id.to_owned() };
        let links = [link("Top\\CH2", "BOX\\PART"), link("Top", "CONN"), link("", "")];
        let l = Links::of(&schematic, &drawn.groups);
        let places = l.places(&schematic, &links, &board.footprints);
        assert_eq!(places.iter().map(Option::is_some).collect::<Vec<_>>(), [true, true, false]);
        l.name_parts(&mut schematic, &places, &board.footprints, false, &source.listing.channels);
        l.name_footprints(&mut schematic, &places, &board.footprints);
        let import =
            Import { name: "a".to_owned(), schematic: Some(schematic), ..Import::default() };
        let circuit = import.circuit().unwrap();
        let schematic = import.schematic.as_ref().unwrap();
        report = Report::default();
        let joined = join(&circuit, schematic, &mut board, &places, &mut report);
        // The connector has pads on the nets of the first two, and none on the third.
        assert_eq!(board.nets, ["", "/SIG1", "/SIG2", "/COMMON", "LEFT"]);
        assert_eq!(joined.nets, [0, 1, 2, 3, 4]);
        assert_eq!(board.footprints[0].sheet_name, "/CH1-2/CH2/");
        assert!(board.footprints[2].board_only);
        let notes: Vec<String> = report.notes.iter().map(|n| n.items.join(";")).collect();
        assert_eq!(notes, ["X", "R1_CH1", "J1.3 no net / /COMMON"]);
    }
}
