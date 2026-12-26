//! A small design, written the way new versions of Capture write them.

use super::Design;
use crate::pair::{self, Names};
use ecad_board::{Layer, LayerSet};
use ecad_geom::pt;
use ecad_import::board::{Board, Field, Footprint, Pad, Text};
use ecad_import::{Compound, Import};
use std::collections::BTreeMap;

type Made = Vec<u8>;

fn join(parts: &[&[u8]]) -> Made {
    parts.concat()
}

fn short(v: i32) -> Made {
    (v as i16).to_le_bytes().to_vec()
}

fn long(v: i32) -> Made {
    v.to_le_bytes().to_vec()
}

fn place(x: i32, y: i32) -> Made {
    join(&[&short(x), &short(y)])
}

fn wide(x: i32, y: i32) -> Made {
    join(&[&long(x), &long(y)])
}

fn text(t: &str) -> Made {
    join(&[&short(t.len() as i32), t.as_bytes(), &[0]])
}

fn list(all: &[Made]) -> Made {
    join(&[&short(all.len() as i32), &all.concat()])
}

const NONE: [u8; 2] = [0; 2];

/// The texts that all of a file shares. The first one is empty.
struct Texts(Vec<&'static str>);

impl Texts {
    fn at(&mut self, t: &'static str) -> Made {
        let at = self.0.iter().position(|o| *o == t).unwrap_or_else(|| {
            self.0.push(t);
            self.0.len() - 1
        });
        long(at as i32)
    }
}

/// A record in its frame. The first length is that of the whole, the others lead to the ends of
/// its parts, the last ones first.
fn record(kind: u8, lengths: usize, parts: &[Made]) -> Made {
    let mark = join(&[&[kind], &NONE, &[0xff, 0xe4, 0x5c, 0x39], &long(0)]);
    let mut ends = Vec::new();
    let mut end = mark.len();
    for part in parts {
        end += part.len();
        ends.push(end);
    }
    ends.reverse();
    let mut out = Made::new();
    for i in 0..lengths {
        let left = 9 * (lengths - 1 - i);
        let end = ends.get(i).or(ends.last()).copied().unwrap_or(end);
        out.extend(join(&[&[kind], &long((left + end) as i32), &long(0)]));
    }
    join(&[&out, &mark, &parts.concat()])
}

/// A pin of a symbol, with the end where wires go first.
fn lead(name: &str, tip: (i32, i32), root: (i32, i32), kind: i32) -> Made {
    let body = [text(name), wide(root.0, root.1), wide(tip.0, tip.1), short(1), short(0)].concat();
    record(26, 2, &[body, long(kind)])
}

fn symbol(kind: u8, name: &str, size: (i32, i32), pins: &[Made]) -> Made {
    let line = join(&[&wide(0, 0), &wide(size.0, size.1), &long(0), &long(1), &long(1), &long(0)]);
    let item = join(&[&[40, 40], &long(line.len() as i32 + 8), &long(0), &line]);
    let corners = join(&[&place(0, 0), &place(size.0, size.1)]);
    let first = join(&[&text(name), &text(""), &long(48), &list(&[item]), &corners]);
    let second = join(&[&list(pins), &NONE]);
    let tail = join(&[&text(""), &text(""), &text("R"), &text(""), &short(1)]);
    match kind {
        24 => record(kind, 5, &[first, second, tail]),
        _ => record(kind, 4, &[first, second]),
    }
}

fn resistor() -> Made {
    let pins = [lead("A", (0, 10), (10, 10), 4), lead("B", (40, 10), (30, 10), 4)];
    let cell = record(6, 3, &[join(&[&text("RES"), &text(""), &NONE])]);
    let numbers = [join(&[&text("1"), &[0]]), join(&[&text("2"), &[0]])];
    let unit = record(32, 2, &[join(&[&text(""), &text(""), &list(&numbers)])]);
    let names = [text("RES"), text(""), text("R"), text(""), text("R0603")].concat();
    let package = record(31, 3, &[join(&[&names, &list(&[unit])])]);
    let symbols = list(&[symbol(24, "RES.Normal", (40, 20), &pins)]);
    join(&[&short(1), &cell, &symbols, &package])
}

fn paper() -> Made {
    let zones = [short(0), short(0), vec![0; 2 + 8 + 48 + 24], vec![0; 32]].concat();
    [vec![0; 24], long(11_000), long(8500), long(100), short(0), zones].concat()
}

fn pin_at(slot: i32, at: (i32, i32), wire: i32, net: i32) -> Made {
    record(16, 2, &[join(&[&short(slot), &place(at.0, at.1), &long(wire), &long(net), &NONE])])
}

/// What a page holds, each as a list.
#[derive(Default)]
struct Sheet {
    nets: Vec<Made>,
    wires: Vec<Made>,
    parts: Vec<Made>,
    ports: Vec<Made>,
    powers: Vec<Made>,
    links: Vec<Made>,
}

impl Sheet {
    fn wire(&mut self, net: i32, name: &str, from: (i32, i32), to: (i32, i32)) {
        let ends = join(&[&wide(from.0, from.1), &wide(to.0, to.1), &[0]]);
        let id = 100 + self.wires.len() as i32;
        let body = join(&[&long(id), &long(net), &long(48), &ends, &NONE, &NONE]);
        self.wires.push(record(20, 2, &[join(&[&body, &long(3), &long(5)])]));
        self.nets.push(join(&[&text(name), &long(net)]));
    }

    fn part(&mut self, t: &mut Texts, id: i32, name: &str, at: (i32, i32), nets: [i32; 2]) {
        let (none, value) = (t.at(""), t.at("10k"));
        let head = join(&[&none, &none, &text("RES.Normal"), &long(id), &[0; 8]]);
        let head = join(&[&head, &place(at.0, at.1), &[48, 0, 0, 0], &NONE, &[0]]);
        let pins = [(1, 0), (2, 40)];
        let pins = pins.map(|(i, x)| pin_at(i, (at.0 + x, at.1 + 10), 0, nets[i as usize - 1]));
        let rest = join(&[&text(name), &value, &[0; 10], &list(&pins), &text("RES"), &short(0)]);
        self.parts.push(record(13, 4, &[head, rest]));
    }

    /// The beginning of all things but parts.
    fn head(name: &Made, none: &Made, symbol: &str, id: i32, at: (i32, i32), size: i32) -> Made {
        let far = place(at.1 + size, at.0 + size);
        let corners = join(&[&place(at.1, at.0), &far, &place(at.0, at.1)]);
        join(&[name, none, &text(symbol), &long(id), &corners, &[48, 0, 0, 0], &NONE])
    }

    /// A sign of a net, which connects at the left of its upper edge.
    fn sign(t: &mut Texts, kind: u8, name: &'static str, symbol: &str, at: (i32, i32)) -> Made {
        let head = Sheet::head(&t.at(name), &t.at(""), symbol, 50, at, 20);
        record(kind, if kind == 23 { 3 } else { 2 }, &[join(&[&head, &[0]])])
    }

    /// A box for a folder, with a pin on its left.
    fn block(
        &mut self,
        t: &mut Texts,
        id: i32,
        name: &'static str,
        goal: [&'static str; 2],
        at: (i32, i32),
        net: i32,
    ) {
        let head = Sheet::head(&t.at(name), &t.at(""), "", id, at, 40);
        let own = symbol(24, "", (40, 40), &[lead("IN", (0, 20), (0, 20), 0)]);
        let pins = list(&[pin_at(1, (at.0, at.1 + 20), 0, net)]);
        let (none, file, folder) = (t.at(""), t.at(goal[0]), t.at(goal[1]));
        let rest = [text(name), none, file, folder, short(0), pins].concat();
        self.parts.push(record(12, 3, &[join(&[&head, &[24], &own]), rest]));
    }

    fn make(self, name: &str) -> Made {
        let head = [text(name), text("A"), paper()].concat();
        let signs = |all: &[Made]| {
            let all: Vec<Made> = all.iter().map(|s| join(&[s, &[0; 5]])).collect();
            list(&all)
        };
        let nets = join(&[&NONE, &NONE, &NONE, &list(&self.nets)]);
        let things = [list(&self.wires), list(&self.parts), list(&self.ports)].concat();
        let signs = [signs(&self.powers), signs(&self.links)].concat();
        record(10, 2, &[join(&[&head, &nets, &things, &signs, &NONE, &NONE, &NONE])])
    }
}

/// What the parts of a folder are called in one use of it, and what is in its blocks.
fn scope(t: &mut Texts, parts: &[(i32, &str)], blocks: &[(i32, &'static str, Made)]) -> Made {
    let none = t.at("");
    let one = |owner: i32, folder: &str, name: &str, inner: &Made| {
        let head = join(&[&long(owner), &long(owner), &[0x42], &[0; 8]]);
        let head = join(&[&head, &text(folder), &text(name), &none, &NONE]);
        join(&[&record(0x42, 1, &[]), &head, inner])
    };
    let empty = join(&[&NONE, &NONE, &long(0), &NONE]);
    let mut all: Vec<Made> = parts.iter().map(|(id, name)| one(*id, "", name, &empty)).collect();
    all.extend(blocks.iter().map(|(id, folder, inner)| one(*id, folder, "", inner)));
    join(&[&NONE, &NONE, &long(0), &list(&all)])
}

fn library(t: &Texts, head: &str, top: &str) -> Made {
    let mut first = head.as_bytes().to_vec();
    first.resize(32, 0);
    let first = join(&[&first, &short(3), &short(2), &[0; 12], &short(1), &NONE, &[0; 8]]);
    let strings: Vec<Made> = t.0.iter().map(|s| text(s)).collect();
    let strings = join(&[&long(strings.len() as i32), &strings.concat()]);
    let empty = text("").repeat(8);
    join(&[&first, &empty, &paper(), &strings, &NONE, &[0; 8], &text(top)])
}

fn symbols() -> Vec<(String, Made)> {
    let sign = |kind, name: &str| symbol(kind, name, (20, 20), &[lead("", (0, 0), (0, 0), 7)]);
    [("GND", 33), ("PORT", 34), ("OFF", 35)]
        .map(|(name, kind)| (format!("Symbols/{name}"), sign(kind, name)))
        .into_iter()
        .chain([("Packages/RES".to_owned(), resistor())])
        .collect()
}

fn file(t: &Texts, top: &str, streams: Vec<(String, Made)>) -> Made {
    let first = ("Library".to_owned(), library(t, "OrCAD Windows Design", top));
    Compound::new(std::iter::once(first).chain(symbols()).chain(streams)).write().unwrap()
}

/// A folder whose port leads to a resistor to ground.
fn cell(t: &mut Texts) -> Made {
    let mut page = Sheet::default();
    page.part(t, 7, "R?", (100, 100), [1, 2]);
    page.wire(1, "IN", (50, 110), (100, 110));
    page.wire(2, "GND", (140, 110), (170, 110));
    page.ports.push(Sheet::sign(t, 23, "IN", "PORT", (50, 110)));
    page.powers.push(Sheet::sign(t, 37, "GND", "GND", (170, 110)));
    page.make("Cell page")
}

/// Two pages, a folder that is used twice, and a block for another file.
fn design() -> Made {
    design_with(Vec::new())
}

fn design_with(more: Vec<(String, Made)>) -> Made {
    let mut t = Texts(vec![""]);
    let mut one = Sheet::default();
    one.part(&mut t, 1, "R1", (100, 100), [1, 2]);
    one.wire(1, "GND", (60, 110), (100, 110));
    one.powers.push(Sheet::sign(&mut t, 37, "GND", "GND", (60, 110)));
    one.wire(2, "N00002", (140, 110), (200, 110));
    one.block(&mut t, 21, "First", ["", "Cell"], (200, 90), 2);
    one.block(&mut t, 22, "Second", ["", "CELL"], (200, 190), 3);
    one.wire(3, "SIG", (150, 210), (200, 210));
    one.links.push(Sheet::sign(&mut t, 38, "SIG", "OFF", (150, 210)));
    one.block(&mut t, 23, "Third", ["Other\\Part.dsn", "Inside"], (200, 290), 4);
    one.wire(4, "SIG4", (150, 310), (200, 310));
    let mut two = Sheet::default();
    two.part(&mut t, 2, "R2", (100, 100), [3, 1]);
    two.wire(3, "SIG", (60, 110), (100, 110));
    two.links.push(Sheet::sign(&mut t, 38, "SIG", "OFF", (60, 110)));
    two.wire(1, "GND", (140, 110), (170, 110));
    two.powers.push(Sheet::sign(&mut t, 37, "GND", "GND", (170, 110)));
    let cell = cell(&mut t);

    let inner = [("First", 21, "R3"), ("Second", 22, "R4"), ("Third", 23, "R5")];
    let inner = inner.map(|(_, id, name)| (id, "Cell", scope(&mut t, &[(7, name)], &[])));
    let tree = scope(&mut t, &[(1, "R1"), (2, "R2")], &inner);
    let tree = join(&[&[0x42], &[0; 8], &text(""), &[0; 7], &NONE, &tree]);
    let streams = [
        ("Views/Top/Pages/One", one.make("One")),
        ("Views/Top/Pages/Two", two.make("Two")),
        ("Views/Cell/Pages/Cell page", cell),
        ("Views/Top/Hierarchy/Hierarchy", tree),
    ];
    let streams = streams.map(|(name, data)| (name.to_owned(), data)).into_iter();
    file(&t, "Top", streams.chain(more).collect())
}

/// The file that one block of the design is in.
fn other() -> Made {
    let mut t = Texts(vec![""]);
    let page = cell(&mut t);
    file(&t, "Inside", vec![("Views/Inside/Pages/Cell page".to_owned(), page)])
}

/// The pins on each net.
fn nets(import: &Import) -> BTreeMap<String, Vec<String>> {
    let circuit = import.circuit().unwrap();
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in &circuit.components {
        for t in &c.terminals {
            out.entry(t.net.clone()).or_default().push(format!("{}.{}", c.reference, t.number));
        }
    }
    out.values_mut().for_each(|pins| pins.sort());
    out
}

fn notes(import: &Import) -> String {
    import.report.to_string()
}

#[test]
fn a_design_with_all_its_files() {
    let files = |path: &str| (path == "Other\\Part.dsn").then(other);
    let done = crate::import("Main", &design(), &files).unwrap();
    let all = nets(&done);
    assert_eq!(all["GND"], ["R1.1", "R2.2", "R3.2", "R4.2", "R5.2"], "{all:?}\n{}", notes(&done));
    let has = |pins: &[&str]| all.values().any(|p| p == pins);
    assert!(has(&["R1.2", "R3.1"]) && has(&["R2.1", "R4.1"]) && has(&["R5.1"]), "{all:?}");
    let text = notes(&done);
    assert!(text.contains("all 4 nets with their 10 pins are the same"), "{text}");
    assert!(!text.contains("Missing:"), "{text}");

    let schematic = done.schematic.as_ref().unwrap();
    let names: Vec<&str> =
        schematic.tops.iter().map(|p| schematic.pages[*p].name.as_str()).collect();
    assert_eq!(names, ["One", "Two"]);
    let part = &schematic.pages[schematic.tops[0]].parts[0];
    assert_eq!((part.field("Value"), part.field("Footprint")), ("10k", "R0603"));
}

#[test]
fn a_file_that_is_not_there() {
    let done = crate::import("Main", &design(), &|_| None).unwrap();
    let text = notes(&done);
    assert!(text.contains("Put the files next to this one and open it again: Part"), "{text}");
    assert_eq!(nets(&done)["GND"].len(), 4);
}

#[test]
fn versions_of_the_product() {
    let list = |text: &[u8]| join(&[&long(text.len() as i32), text]);
    let texts = |all: &[&str]| {
        let all: Vec<Made> = all.iter().map(|t| text(t)).collect();
        join(&[&long(all.len() as i32), &all.concat()])
    };
    // The resistor of the lower page, in both uses of it.
    let info = [texts(&["G-S"]), texts(&["1"]), long(1), texts(&["Value"]), texts(&["22k"])];
    let info = join(&[&long(1), &long(7), &info.concat(), &long(0)]);
    let store = "CIS/VariantStore";
    let streams = [
        (format!("{store}/BOM/BOMDataStream"), list(b"2\xf9Lite\xf9Full")),
        (format!("{store}/BOM/Lite/Lite"), list(b"2\xf9Common\xf9G")),
        (format!("{store}/BOM/Full/Full"), list(b"1\xf9G_S")),
        (format!("{store}/Groups/G/G"), list(b"0\xb01~0\xb02~1")),
        (
            format!("{store}/Groups/G/UpdateStorageGroupDataStream"),
            list(b"2\xb0Value^Maker\xc01k^X~"),
        ),
        ("Views/Cell/CISSchematic/SchematicInfoStorage/Cell page".to_owned(), info),
        (format!("{store}/Groups/G/S/S"), list(b"0\xb01~1")),
    ];
    let done = crate::import("Main", &design_with(streams.into()), &|_| None).unwrap();
    assert!(!notes(&done).contains("could not be read"), "{}", notes(&done));
    let schematic = done.schematic.as_ref().unwrap();
    assert_eq!(schematic.variants, ["Lite", "Full"]);
    let mut found = Vec::new();
    for p in schematic.pages.iter().flat_map(|p| &p.parts) {
        for v in &p.variants {
            let fields: Vec<String> = v.fields.iter().map(|(n, v)| format!("{n}={v}")).collect();
            let name = schematic.reference(p, v.path.as_deref().unwrap_or_default());
            found.push(format!("{name} {} {} {}", v.name, v.not_fitted, fields.join(" ")));
        }
    }
    found.sort();
    let wanted = [
        "R1 Lite true ",
        "R2 Lite false Value=1k Maker=X",
        "R3 Full false Value=22k",
        "R4 Full false Value=22k",
    ];
    assert_eq!(found, wanted);
}

#[test]
fn parts_of_a_library() {
    let library = crate::import_library("Any", &design()).unwrap();
    let names: Vec<&str> = library.symbols.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["RES", "GND"]);
    assert_eq!(library.symbols[0].items.len(), 3);
    assert!(library.report.notes.is_empty(), "{}", library.report);
}

#[test]
fn a_board_and_its_schematic() {
    let mut done = crate::import("Main", &design(), &|_| None).unwrap();
    let pad = |number: &str, net| {
        let size = pt(1_000_000, 1_000_000);
        Pad { net, ..Pad::smd(number, pt(0, 0), size, LayerSet::of(&[Layer::F_CU])) }
    };
    let part = |name: &str, nets: [usize; 2]| {
        let field = |name: &str, text: &str| Field {
            name: name.to_owned(),
            text: Text::hidden(text, false),
        };
        Footprint {
            library: "Main".to_owned(),
            name: "RESC1608".to_owned(),
            fields: vec![field("Reference", name)],
            pads: vec![pad("1", nets[0]), pad("2", nets[1])],
            ..Footprint::default()
        }
    };
    let board = Board {
        nets: ["", "GND", "N00002", "SIG"].map(str::to_owned).to_vec(),
        footprints: vec![
            part("r1", [1, 2]),
            part("R2", [3, 1]),
            part("R3", [2, 1]),
            part("R4", [3, 1]),
        ],
        ..Board::default()
    };
    pair::add(&mut done, Import { board: Some(board), ..Import::default() });
    let text = notes(&done);
    assert!(text.contains("agree on all 3 nets of the 4 parts"), "{text}");
    let schematic = done.schematic.as_ref().unwrap();
    let part = &schematic.pages[schematic.tops[0]].parts[0];
    assert_eq!(part.field("Footprint"), "Main:RESC1608");
    let board = done.board.as_ref().unwrap();
    assert_eq!(board.nets, ["", "GND", "/One/First/IN", "SIG"]);
}

#[test]
fn what_belongs_together() {
    let names = Names::read(&design()).unwrap();
    assert!(!names.is_board() && names.likeness(&names, true).is_none());
}

#[test]
fn pages_that_cannot_be_read() {
    let file = Compound::read(&design()).unwrap();
    let streams = file.streams().iter().map(|s| {
        let is_page = s.path.contains("/Pages/");
        (s.path.clone(), if is_page { vec![10; 40] } else { s.data.clone() })
    });
    let done = crate::import("Main", &Compound::new(streams).write().unwrap(), &|_| None).unwrap();
    assert!(notes(&done).contains("could not be read, so something can be missing"));
    assert!(done.circuit().unwrap().components.is_empty());
}

/// Files that end too early or have wrong bytes must not stop the program.
#[test]
fn damaged_files() {
    let design = design();
    for cut in (0..design.len()).step_by(97) {
        crate::import("Main", &design[..cut], &|_| None);
    }
    let file = Compound::read(&design).unwrap();
    for stream in file.streams() {
        for at in (0..stream.data.len()).step_by(7) {
            for value in [0, 0xff, stream.data[at].wrapping_add(1)] {
                let streams = file.streams().iter().map(|s| {
                    let mut data = s.data.clone();
                    if s.path == stream.path {
                        data[at] = value;
                    }
                    (s.path.clone(), data)
                });
                if let Some(d) = Design::read(&Compound::new(streams)) {
                    super::import("Main", d, &|_| None);
                }
            }
        }
    }
}
