//! A small design made for this: two sheets with turned and mirrored parts, a part with two units,
//! and its board.

use ecad_board::{Board, Layer};
use ecad_geom::Pt;
use ecad_import::board::Mounting;
use ecad_import::schematic::{LabelKind, Page, Power, SymbolThing};
use ecad_import::{Import, Schematic};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Where a part is on a sheet: its place, quarter turns against the clock, and whether it was
/// mirrored before that.
#[derive(Clone, Copy)]
struct At(f64, f64, u32, bool);

impl At {
    /// In a sheet, everything is where one sees it.
    fn seen(self, x: f64, y: f64) -> (f64, f64) {
        let mut p = (if self.3 { -x } else { x }, y);
        for _ in 0..self.2 {
            p = (p.1, -p.0);
        }
        (self.0 + p.0, self.1 + p.1)
    }

    /// A pin that wires reach at a place, with its body in this direction.
    fn pin(self, number: &str, name: &str, (x, y): (f64, f64), (dx, dy): (f64, f64)) -> String {
        let (a, b) = (self.seen(x, y), self.seen(x + dx, y + dy));
        let line = format!("M {} {} L {} {}", a.0, a.1, b.0, b.1);
        format!(
            "P~show~0~{number}~{}~{}~0~p{number}~0^^{}~{}^^{line}~#880000^^1~{}~{}~0~{name}~start~~~#0000FF\
             ^^1~{}~{}~0~{number}~end~~~#0000FF^^0~0~0^^0~",
            a.0, a.1, a.0, a.1, b.0, b.1, a.0, a.1
        )
    }

    fn line(self, points: &[(f64, f64)]) -> String {
        let points = points.iter().map(|p| self.seen(p.0, p.1));
        let points: Vec<String> = points.map(|p| format!("{} {}", p.0, p.1)).collect();
        format!("PL~{}~#880000~1~0~none~l{}~0", points.join(" "), points.len())
    }

    fn part(self, reference: &str, value: &str, package: &str, lines: &[String]) -> String {
        let At(x, y, turn, _) = self;
        format!(
            "LIB~{x}~{y}~package`{package}`BOM_Supplier Part`C1`spicePre`{}`~{}~0~{reference}~~~0~~yes~yes\
             #@$T~N~{x}~{}~0~#000080~Arial~~~~~comment~{value}~1~start~n~0~pinpart\
             #@$T~P~{x}~{}~0~#000080~Arial~~~~~comment~{reference}~1~start~r~0~pinpart#@${}",
            &reference[..1],
            turn * 90,
            y + 20.0,
            y - 20.0,
            lines.join("#@$")
        )
    }

    /// Wires reach a resistor 20 to the left and to the right. Its left end has a mark.
    fn resistor(self, reference: &str, value: &str) -> String {
        let lines = [
            self.pin("1", "A", (-20.0, 0.0), (10.0, 0.0)),
            self.pin("2", "B", (20.0, 0.0), (-10.0, 0.0)),
            self.line(&[(-10.0, -4.0), (10.0, -4.0), (10.0, 4.0), (-10.0, 4.0), (-10.0, -4.0)]),
            self.line(&[(-7.0, -4.0), (-7.0, 0.0)]),
        ];
        self.part(reference, value, "R0603", &lines)
    }

    /// A gate of a part that has two: its input is 20 to the left, its output 20 to the right.
    fn gate(self, reference: &str, first: u32) -> String {
        let lines = [
            self.pin(&first.to_string(), "IN", (-20.0, 0.0), (10.0, 0.0)),
            self.pin(&(first + 1).to_string(), "OUT", (20.0, 0.0), (-10.0, 0.0)),
            self.line(&[(-10.0, -10.0), (10.0, 0.0), (-10.0, 10.0), (-10.0, -10.0)]),
        ];
        self.part(reference, "GATES", "SOT-4", &lines)
    }
}

fn wire(points: &str) -> String {
    format!("W~{points}~#008800~1~0~none~w~0")
}

fn label(name: &str, x: i32, y: i32) -> String {
    format!("N~{x}~{y}~0~#0000FF~{name}~n~start~{x}~{y}~Times New Roman~7pt~0")
}

fn ground(x: i32, y: i32) -> String {
    let (a, b) = (y + 10, x + 9);
    format!(
        "F~part_netLabel_gnD~{x}~{y}~0~f~~0^^{x}~{y}^^GND~#000000~{x}~{}~0~start~1~Times New Roman~9pt~t\
         ^^PL~{x} {a} {x} {y}~#000000~1~0~none~g1~0^^PL~{} {a} {b} {a}~#000000~1~0~none~g2~0",
        y + 26,
        x - 9
    )
}

fn sheet(title: &str, shapes: &[String]) -> Value {
    let head = json!({"docType": "1", "x": "0", "y": "0"});
    json!({"docType": "1", "title": title, "dataStr": {"head": head, "canvas": "CA~1000~1000", "shape": shapes}})
}

/// R1 goes to the first gate, and that to R2 on the next sheet, once by name and once by a port.
/// The second gate is mirrored.
fn schematic() -> Value {
    let first = [
        At(100.0, 100.0, 0, false).resistor("R1", "1k"),
        At(200.0, 100.0, 0, false).gate("U1.1", 1),
        wire("120 100 180 100"),
        wire("80 100 80 130"),
        ground(80, 130),
        wire("220 100 260 100"),
        label("MID", 230, 100),
        At(400.0, 100.0, 2, false).resistor("R4", "1k"),
        wire("420 100 420 130"),
        ground(420, 130),
        // Marks for open pins.
        "O~380~100~o~M 376 96 L 384 104 M 384 96 L 376 104~#33cc33~0".to_owned(),
    ];
    let second = [
        At(100.0, 100.0, 1, false).resistor("R2", "2k"),
        At(200.0, 100.0, 0, true).gate("U1.2", 3),
        At(300.0, 100.0, 3, true).resistor("R3", "1k"),
        wire("100 80 100 60"),
        label("MID", 100, 60),
        // The input of the mirrored gate is on its right.
        wire("220 100 260 100 260 60 300 60 300 80"),
        wire("100 120 100 150 180 150 180 100"),
        wire("300 120 300 150"),
        ground(300, 150),
    ];
    let sheets = json!([sheet("Main", &first), sheet("Rest", &second)]);
    json!({"editorVersion": "6.5.34", "docType": "5", "title": "Small", "schematics": sheets})
}

/// One pad, seen from above.
fn pad(number: &str, x: f64, y: f64, layer: u32, net: &str) -> String {
    let [l, r, t, b] = [x - 2.0, x + 2.0, y - 1.5, y + 1.5];
    format!(
        "PAD~RECT~{x}~{y}~4~3~{layer}~{net}~{number}~0~{l} {t} {r} {t} {r} {b} {l} {b}~0~id{number}{x}~0~~Y~0~0~0.2~{x},{y}"
    )
}

/// A part of the board with its pads in a row, 10 from one to the next.
fn chip(reference: &str, package: &str, (x, y): (f64, f64), layer: u32, nets: &[&str]) -> String {
    let start = x - 5.0 * (nets.len() as f64 - 1.0);
    // From below, the first pad is on the right.
    let place = |i: usize| {
        let i = if layer == 1 { i } else { nets.len() - 1 - i };
        start + 10.0 * i as f64
    };
    let pads = nets.iter().enumerate();
    let pads = pads.map(|(i, net)| pad(&(i + 1).to_string(), place(i), y, layer, net));

    let silk = if layer == 1 { 3 } else { 4 };
    let text = |kind: &str, y: f64, text: &str| {
        format!(
            "TEXT~{kind}~{x}~{y}~0.8~0~0~{silk}~~5~{text}~M {x} {y} L {} {y}~~t{kind}~~0~",
            x + 5.0
        )
    };
    format!(
        "LIB~{x}~{y}~package`{package}`BOM_Supplier Part`C1`~0~~{reference}~{layer}~u~1~0~~yes~~\
         #@${}#@${}#@$TRACK~1~{silk}~~{} {} {} {}~s~0#@${}",
        text("P", y - 6.0, reference),
        text("N", y + 8.0, "1k"),
        x - 4.0,
        y - 3.0,
        x + 4.0,
        y - 3.0,
        pads.collect::<Vec<_>>().join("#@$")
    )
}

fn board(title: &str, shapes: &[String]) -> Value {
    let rule = json!({"trackWidth": 1, "clearance": 0.6, "viaHoleDiameter": 2.4, "viaHoleD": 1.2});
    json!({
        "head": {"docType": "3", "x": "4000", "y": "3000"}, "title": title,
        "canvas": "CA~1000~1000~#000000~yes~#FFFFFF~10~1000~1000~line~0.5~mil~1~45~visible~0.5~4000~3000~0~yes",
        "layers": ["1~TopLayer~#FF0000~true~true~true~", "2~BottomLayer~#0000FF~true~false~true~",
            "3~TopSilkLayer~#FFCC00~true~false~true~", "4~BottomSilkLayer~#66CC33~true~false~true~",
            "10~BoardOutLine~#FF00FF~true~false~true~", "11~Multi-Layer~#C0C0C0~true~false~true~"],
        "DRCRULE": {"Default": rule},
        "shape": shapes,
    })
}

/// The board of the schematic. Its editor made up names for nets without one.
fn whole_board() -> Value {
    let shapes = [
        chip("R1", "R0603", (4020.0, 3020.0), 1, &["GND", "R1_2"]),
        chip("U1", "SOT-4", (4060.0, 3020.0), 1, &["R1_2", "MID", "U1_3", "U1_4"]),
        chip("R2", "R0603", (4060.0, 3050.0), 1, &["U1_4", "MID"]),
        chip("R3", "R0603", (4020.0, 3050.0), 2, &["GND", "U1_3"]),
        "TRACK~1~1~R1_2~4025 3020 4045 3020~t1~0".to_owned(),
        "TRACK~1~1~MID~4055 3020 4065 3050~t2~0".to_owned(),
        "TRACK~1~2~GND~4025 3050 4015 3040 4015 3026~t3~0".to_owned(),
        "TRACK~1~1~GND~4015 3026 4015 3020~t4~0".to_owned(),
        "VIA~4015~3026~2.4~GND~0.6~v1~0".to_owned(),
        "TRACK~1~10~~4000 3000 4100 3000 4100 3070 4000 3070 4000 3000~edge~0".to_owned(),
        "HOLE~4090~3010~3~h1~0".to_owned(),
    ];
    board("Small board", &shapes)
}

/// A zip with these files.
fn zip(files: &[(&str, &Value)]) -> Vec<u8> {
    use std::io::Write;
    let how = zip::write::SimpleFileOptions::default();
    let how = how.compression_method(zip::CompressionMethod::Stored);
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in files {
        out.start_file(*name, how).unwrap();
        out.write_all(content.to_string().as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// The pins of each net, for nets with more than one.
fn nets(i: &Import) -> BTreeMap<String, String> {
    let circuit = i.circuit().expect("it can be read");
    let mut all: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in &circuit.components {
        for t in &c.terminals {
            all.entry(t.net.clone()).or_default().push(format!("{}.{}", c.reference, t.number));
        }
    }
    all.values_mut().for_each(|p| p.sort());
    all.into_iter().filter(|(_, p)| p.len() > 1).map(|(n, p)| (n, p.join(" "))).collect()
}

const NETS: [(&str, &str); 5] = [
    ("GND", "R1.1 R3.1 R4.1"),
    ("MID", "R2.2 U1.2"),
    ("Net-(R1-B)", "R1.2 U1.1"),
    ("Net-(R2-A)", "R2.1 U1.4"),
    ("Net-(R3-B)", "R3.2 U1.3"),
];

fn labels(p: &Page) -> Vec<(&str, LabelKind)> {
    p.labels.iter().map(|l| (l.name.as_str(), l.kind)).collect()
}

fn drawn(i: &Import) -> &Schematic {
    i.schematic.as_ref().unwrap()
}

#[test]
fn a_schematic() {
    let i = crate::import("a", schematic().to_string().as_bytes()).unwrap();
    let expected = NETS.map(|(a, b)| (a.to_owned(), b.to_owned()));
    assert_eq!(nets(&i), BTreeMap::from(expected));
    let s = drawn(&i);
    assert_eq!(s.pages.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Main", "Rest"]);
    // The resistors share a symbol, however they are turned, and so do the gates.
    let real: Vec<_> = s.symbols.iter().filter(|s| s.power == Power::No).collect();
    let units: Vec<_> = real.iter().map(|s| (s.name.as_str(), s.units)).collect();
    assert_eq!(units, [("R", 1), ("GATES", 2)]);
    let part = |page: usize, name: &str| {
        s.pages[page].parts.iter().find(|p| p.field("Reference") == name).unwrap()
    };
    assert_eq!(part(1, "R2").symbol, part(0, "R1").symbol);
    assert_eq!((part(1, "R2").field("Value"), part(1, "R3").field("Value")), ("2k", "1k"));
    assert_eq!((part(0, "U1").unit, part(1, "U1").unit), (1, 2));
    // A name on two sheets counts for both.
    assert_eq!(labels(&s.pages[0]), [("MID", LabelKind::Global)]);
    assert_eq!(labels(&s.pages[1]), [("MID", LabelKind::Global)]);
    assert_eq!(s.pages[0].no_connects.len(), 1);
    let notes = i.report.to_string();
    assert!(notes.contains("field \"Package\"") && !notes.contains("Missing"), "{notes}");
    assert_eq!(part(0, "R1").field("Package"), "R0603");
}

#[test]
fn a_whole_project() {
    let data = zip(&[("a/pcb.json", &whole_board()), ("a/sch.json", &schematic())]);
    let i = crate::import("a", &data).unwrap();
    assert!(i.more.is_empty());
    let notes = i.report.to_string();
    let checked = "agree on all 5 nets of the 4 parts";
    assert!(notes.contains(checked) && !notes.contains("Missing"), "{notes}");
    assert!(notes.contains("not on the board, in the original too: R4"), "{notes}");
    let b = i.board.as_ref().unwrap();
    // The board has the names of the schematic now.
    let mut names: Vec<&str> =
        b.nets.iter().map(String::as_str).filter(|n| !n.is_empty()).collect();
    names.sort();
    assert_eq!(names, NETS.map(|n| n.0));
    let part = |name: &str| b.footprints.iter().find(|f| f.reference() == name).unwrap();
    assert!(["R1", "U1", "R2", "R3"].iter().all(|n| part(n).path.is_some()));
    assert_eq!((part("R1").back, part("R3").back), (false, true));
    assert_eq!(part("R3").mounting, Mounting::Smd);
    // Equal parts have the same footprint, also on the other side.
    assert_eq!(part("R1").name, part("R3").name);
    let at = |name: &str| part(name).pads.iter().map(|p| p.position).collect::<Vec<Pt>>();
    assert_eq!(at("R1"), at("R3"));

    let written = i.write();
    let text = written
        .files
        .iter()
        .find(|(n, _)| n.extension().is_some_and(|e| e == "kicad_pcb"))
        .unwrap()
        .1;
    let read = Board::parse(std::str::from_utf8(text).unwrap()).unwrap();
    let pads: usize = read.footprints.iter().map(|f| f.pads.len()).sum();
    assert_eq!((read.footprints.len(), pads, read.vias.len()), (5, 11, 1));
    let layers =
        [Layer::F_CU, Layer::B_CU].map(|l| read.tracks.iter().filter(|t| t.layer == l).count());
    assert_eq!(layers, [3, 2]);
}

/// A schematic for each board, and one without.
#[test]
fn several_designs() {
    let rename = |v: &Value, from: &str, to: &str| {
        serde_json::from_str::<Value>(&v.to_string().replace(from, to)).unwrap()
    };
    // The other one has parts R11, R12 and so on.
    let other = [rename(&schematic(), "R", "R1"), rename(&whole_board(), "R", "R1")];
    let other = other.map(|v| rename(&rename(&v, "R1ECT", "RECT"), "TR1ACK", "TRACK"));
    let more = [At(0.0, 0.0, 0, false).resistor("R90", "5"), wire("20 0 60 0")];
    let lone = json!({"docType": "5", "title": "Lone", "schematics": [sheet("Only", &more)]});
    let files = [
        ("1.json", &other[0]),
        ("2.json", &whole_board()),
        ("3.json", &lone),
        ("4.json", &schematic()),
        ("5.json", &rename(&other[1], "Small board", "Other / board")),
        ("6.json", &json!({"docType": "3", "head": {"docType": "3"}, "shape": 5})),
    ];
    let i = crate::import("all", &zip(&files)).unwrap();
    let all: Vec<&Import> = std::iter::once(&i).chain(&i.more).collect();
    let names: Vec<&str> = all.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["all", "Other _ board", "Only"]);
    let part =
        |i: &Import| i.schematic.as_ref().unwrap().pages[0].parts[0].field("Reference").to_owned();
    assert_eq!(all.iter().map(|i| part(i)).collect::<Vec<_>>(), ["R1", "R11", "R90"]);
    assert!(all[..2].iter().all(|i| i.report.to_string().contains("agree on all 5 nets")));
    assert!(i.more[1].board.is_none());
}

#[test]
fn a_library() {
    let at = At(400.0, 300.0, 0, false);
    let head =
        |kind: &str, more: Value| json!({"docType": kind, "x": "400", "y": "300", "c_para": more});
    let inside = |line: String| line.split("#@$").skip(3).map(str::to_owned).collect::<Vec<_>>();
    // Parts of the shop come with their footprint.
    let part = json!({"result": {
        "title": "RC0603",
        "dataStr": {"head": head("2", json!({"pre": "R?", "name": "RC0603", "package": "R0603", "BOM_Supplier Part": "C5"})),
            "shape": inside(at.resistor("R1", "1k"))},
        "packageDetail": {"title": "R0603", "dataStr": {"head": head("4", json!({"package": "R0603"})),
            "layers": [], "shape": [pad("1", 395.0, 300.0, 1, ""), pad("2", 405.0, 300.0, 1, "")]}},
    }});
    let l = crate::import_library(part.to_string().as_bytes()).unwrap();
    assert_eq!((l.symbols.len(), l.board.footprints.len()), (1, 1));
    let value =
        |name: &str| l.symbols[0].fields.iter().find(|f| f.name == name).unwrap().value.as_str();
    assert_eq!((l.symbols[0].name.as_str(), value("Reference")), ("RC0603", "R"));
    assert!(value("Footprint").ends_with("R0603"), "{}", value("Footprint"));
    assert_eq!(l.board.footprints[0].name, "R0603");
    let pads: Vec<Pt> = l.board.footprints[0].pads.iter().map(|p| p.position).collect();
    assert_eq!(pads, [Pt { x: -1_270_000, y: 0 }, Pt { x: 1_270_000, y: 0 }]);

    // The units of a part are drawings of their own.
    let unit = |name: &str, first| {
        json!({"title": name, "dataStr": {"head": head("2", json!({"pre": "U?", "name": name})),
            "shape": inside(at.gate(name, first))}})
    };
    let whole = json!({"result": {
        "title": "GATES", "dataStr": {"head": head("2", json!({"pre": "U?", "name": "GATES"})), "shape": []},
        "subparts": [unit("GATES.1", 1), unit("GATES.2", 3)],
    }});
    let l = crate::import_library(whole.to_string().as_bytes()).unwrap();
    let names: Vec<_> = l.symbols.iter().map(|s| (s.name.as_str(), s.units)).collect();
    assert_eq!(names, [("GATES", 2)]);
    let pins = l.symbols[0].items.iter().filter_map(|i| match &i.thing {
        SymbolThing::Pin(p) => Some((i.unit, p.number.as_str())),
        _ => None,
    });
    assert_eq!(pins.collect::<Vec<_>>(), [(1, "1"), (1, "2"), (2, "3"), (2, "4")]);

    // A design gives its parts, each once.
    let data = zip(&[("pcb.json", &whole_board()), ("sch.json", &schematic())]);
    let l = crate::import_library(&data).unwrap();
    let mut names: Vec<&str> = l.symbols.iter().map(|s| s.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["GATES", "R"]);
    let mut names: Vec<&str> = l.board.footprints.iter().map(|f| f.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["R0603", "SOT-4"]);
    assert!(crate::has_design(&data) && !crate::has_design(part.to_string().as_bytes()));
}

#[test]
fn names_and_buses() {
    let port = "F~part_netLabel_netPort~160~100~0~f~~0^^160~100^^OUT~#000000~170~104~0~start~1~Times New Roman~9pt~t\
        ^^PL~160 100 165 95 185 95 185 105 165 105 160 100~#000000~1~0~none~g~0";
    let first = [
        At(100.0, 100.0, 0, false).resistor("R1", "1k"),
        wire("120 100 160 100"),
        port.to_owned(),
        At(100.0, 200.0, 0, false).resistor("R2", "1k"),
        wire("120 200 150 200"),
        label("D0", 130, 200),
        "BE~0~150~200~160~210~e~0".to_owned(),
        "B~160 210 160 260~#008800~2~0~none~b~0".to_owned(),
        // This name is only on one sheet, twice.
        At(100.0, 300.0, 0, false).resistor("R3", "1k"),
        label("D0", 80, 300),
    ];
    let second = [At(100.0, 100.0, 2, true).resistor("R4", "1k"), label("OUT", 120, 100)];
    let data = json!({"schematics": [sheet("", &first), sheet("", &second)]});
    let i = crate::import("a", data.to_string().as_bytes()).unwrap();
    let s = drawn(&i);
    assert_eq!(s.pages.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Sheet 1", "Sheet 2"]);
    let expected = [("/Sheet 1/D0", "R2.2 R3.1"), ("OUT", "R1.2 R4.2")];
    let own: BTreeMap<_, _> = nets(&i).into_iter().collect();
    let own: Vec<(&str, &str)> = own.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(own, expected);
    assert_eq!(s.pages[0].entries.len(), 1);
}
