//! A small project in both versions of the files, and its parts as libraries.

use super::row;
use ecad_geom::{Geometry, Pt, pt};
use ecad_import::board::Layer;
use ecad_import::schematic::SymbolThing;
use ecad_import::{Import, Library};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::Write;

/// A thing by its kind, its id, and its values with the names of version 3.
type Thing = (&'static str, String, Value);

fn thing(kind: &'static str, id: impl ToString, values: Value) -> Thing {
    (kind, id.to_string(), values)
}

/// A drawing: its type in both versions, its id, its title, and what is in it.
struct Drawing {
    kind: [&'static str; 2],
    id: &'static str,
    about: Value,
    things: Vec<Thing>,
    /// Lines that have nothing in common in the two versions.
    lines: [Vec<String>; 2],
}

impl Drawing {
    fn of(kind: [&'static str; 2], id: &'static str, about: Value, things: Vec<Thing>) -> Drawing {
        Drawing { kind, id, about, things, lines: Default::default() }
    }

    fn is_sheet(&self) -> bool {
        matches!(self.kind[1], "SCH_PAGE" | "SYMBOL")
    }

    /// As a file of version 2.
    fn old(&self) -> String {
        let mut out = vec![json!(["DOCTYPE", self.kind[0], "1.1"]), json!(["HEAD", self.about])];
        for (kind, id, values) in &self.things {
            let names =
                if self.is_sheet() { row::sheet_names(kind) } else { row::board_names(kind) };
            // Shapes are lists there.
            let value = |n: &&str| match *n {
                "id" => json!(id),
                "defaultPad" => {
                    let p = &values[*n];
                    json!([p["padType"], p["width"], p["height"], 0])
                }
                "pourType" => json!([values[*n]["pourType"], values[*n]["fineness"]]),
                n => values.get(n).cloned().unwrap_or_default(),
            };
            let all: Vec<Value> =
                [json!(kind)].into_iter().chain(names.iter().map(value)).collect();
            out.push(Value::Array(all));
        }
        lines(out.iter().map(Value::to_string).chain(self.lines[0].iter().cloned()))
    }

    /// As a part of a file of version 3, where y goes down on sheets and wires are single lines.
    fn new(&self) -> String {
        let row = |head: Value, values: &Value| format!("{head}||{values}|");
        let mut out = vec![row(
            json!({"type": "DOCHEAD"}),
            &json!({"docType": self.kind[1], "uuid": self.id}),
        )];
        out.push(row(json!({"type": "META", "id": "META"}), &self.about));
        for (i, (kind, id, values)) in self.things.iter().enumerate() {
            let mut values = values.as_object().cloned().unwrap_or_default();
            let mut add = |kind: &str, id: Value, values: &Map<String, Value>| {
                let head = json!({"type": kind, "id": id, "ticket": i});
                out.push(row(head, &Value::Object(values.clone())));
            };
            if self.is_sheet() {
                for (_, v) in values.iter_mut().filter(|(n, _)| n.to_lowercase().contains('y')) {
                    if let Some(y) = v.as_f64() {
                        *v = json!(-y);
                    }
                }
            }
            for (i, l) in
                values.remove("lines").iter().flat_map(|l| l.as_array().unwrap()).enumerate()
            {
                let y = |i: usize| -l[i].as_f64().unwrap();
                let line = json!({"lineGroup": id, "startX": l[0], "startY": y(1), "endX": l[2], "endY": y(3)});
                add("LINE", json!(format!("{id}-{i}")), line.as_object().unwrap());
            }
            let ids = row::id_names(kind);
            let id = match ids.is_empty() {
                true => json!(id),
                false => {
                    let own = ids.iter().map(|n| values.remove(*n).unwrap_or_default());
                    let all: Vec<Value> = [json!(kind)].into_iter().chain(own).collect();
                    json!(Value::Array(all).to_string())
                }
            };
            add(kind, id, &values);
        }
        lines(out.into_iter().chain(self.lines[1].iter().cloned()))
    }
}

fn lines(all: impl Iterator<Item = String>) -> String {
    all.collect::<Vec<_>>().join("\n")
}

fn attr(id: &str, of: &str, key: &str, value: &str) -> Thing {
    let mut v = json!({"parentId": of, "key": key, "value": value, "keyVisible": false, "valueVisible": key == "Designator"});
    if !matches!(key, "Symbol" | "Footprint" | "Device" | "Unique ID") {
        (v["x"], v["y"]) = (json!(0), json!(0));
    }
    thing("ATTR", id, v)
}

/// A pin that ends at this place, 10 long, and goes to the right or to the left.
fn pin(unit: &str, number: &str, x: f64, y: f64) -> Vec<Thing> {
    let id = format!("p{number}");
    let turn = if x < 0.0 { 0 } else { 180 };
    let v =
        json!({"partId": unit, "display": true, "x": x, "y": y, "length": 10, "rotation": turn});
    vec![
        thing("PIN", &id, v),
        attr(&format!("{id}a"), &id, "NAME", &format!("N{number}")),
        attr(&format!("{id}b"), &id, "NUMBER", number),
    ]
}

fn symbol(id: &'static str, title: &str, purpose: u32, things: Vec<Vec<Thing>>) -> Drawing {
    let about = json!({"title": title, "docType": purpose});
    Drawing::of(["SYMBOL"; 2], id, about, things.concat())
}

fn unit(name: &str) -> Vec<Thing> {
    let body = json!({"partId": name, "dotX1": -10, "dotY1": 4, "dotX2": 10, "dotY2": -4});
    vec![
        thing("PART", name, json!({"BBOX": [-20, -4, 20, 4]})),
        thing("RECT", format!("{name}r"), body),
    ]
}

fn symbols() -> Vec<Drawing> {
    let r = vec![unit("R.1"), pin("R.1", "1", -20.0, 0.0), pin("R.1", "2", 20.0, 0.0)];
    let gates = vec![
        unit("G.1"),
        [pin("G.1", "1", -20.0, 0.0), pin("G.1", "2", 20.0, 0.0)].concat(),
        unit("G.2"),
        [pin("G.2", "3", -20.0, 0.0), pin("G.2", "4", 20.0, 0.0)].concat(),
    ];
    let ground = vec![vec![thing("PART", "Ground.1", json!({}))], pin("Ground.1", "1", 0.0, 0.0)];
    vec![
        symbol("sR", "R", 2, r),
        symbol("sG", "Gates", 2, gates),
        symbol("sP", "Ground", 18, ground),
    ]
}

fn pad(number: &str, x: f64) -> Thing {
    let shape = json!({"padType": "RECT", "width": 30, "height": 30});
    let v = json!({"netName": "", "layerId": 1, "num": number, "centerX": x, "centerY": 0, "padAngle": 0,
        "defaultPad": shape, "specialPad": [], "plated": true, "padType": "NORMAL"});
    thing("PAD", format!("f{number}"), v)
}

fn footprint(id: &'static str) -> Drawing {
    let line =
        json!({"layerId": 3, "startX": -10, "startY": 20, "endX": 10, "endY": 20, "width": 6});
    let things = vec![pad("1", -30.0), pad("2", 30.0), thing("LINE", "f3", line)];
    Drawing::of(["FOOTPRINT"; 2], id, json!({"title": "R0603"}), things)
}

/// What one can buy.
fn devices() -> Value {
    json!({
        "dR": {"title": "RC0603", "description": "A resistor", "attributes": {"Symbol": "sR", "Footprint": "fR",
            "Designator": "R?", "Value": "1k", "Name": "={Value}", "Tolerance": "1%", "Add into BOM": "yes"}},
        "dT": {"title": "Test point", "attributes": {"Symbol": "sR", "Footprint": "fS", "Designator": "TP?",
            "Add into BOM": "no"}},
        "dP": {"title": "GND", "attributes": {"Symbol": "sP", "Global Net Name": "GND"}},
    })
}

fn sheet() -> Drawing {
    let part = |id: &'static str, x: i32, y: i32, about: &[(&str, &str)]| {
        let v =
            json!({"partId": "", "x": x, "y": y, "rotation": 0, "isMirror": false, "attrs": {}});
        let about = about.iter().enumerate();
        let about = about.map(|(i, (key, value))| attr(&format!("{id}-{i}"), id, key, value));
        [vec![thing("COMPONENT", id, v)], about.collect()].concat()
    };
    let resistor = |id, x, name, unique| {
        part(id, x, 100, &[("Device", "dR"), ("Designator", name), ("Unique ID", unique)])
    };
    let wire = thing("WIRE", "w1", json!({"lines": [[120, 100, 180, 100]]}));
    let things = vec![
        resistor("c1", 100, "R1", "gge1"),
        resistor("c2", 200, "R2", "gge2"),
        part("c3", 80, 100, &[("Device", "dP")]),
        vec![wire, attr("w1n", "w1", "NET", "MID")],
    ];
    let about = json!({"title": "Main", "schematic": "S"});
    Drawing::of(["SCH", "SCH_PAGE"], "1", about, things.concat())
}

/// Rules: 6 mil in general, 10 for copper areas, and 4 between those and one net.
fn rules() -> [Vec<String>; 2] {
    let table = |zone: f64| -> Vec<Vec<f64>> {
        let value = |i: usize, k: usize| match (i, k) {
            (11, _) => 12.0,
            (7, _) | (_, 7) => zone,
            _ => 6.0,
        };
        (0..13).map(|i| (0..=i).map(|k| value(i, k)).collect()).collect()
    };
    let old = [
        json!(["RULE", "1", "safeClearance", 1, ["mil", table(10.0)]]),
        json!(["RULE", "7", "copperRegion", 1, ["mil", 10, 12, "0", 10, 10, 90, "0"]]),
        json!(["RULE", "7", "Near", 0, ["mil", 4, 12, "0", 10, 10, 90, "0"]]),
        json!(["RULE_SELECTOR", ["NET", "MID"], 4, {"7": "Near"}]),
    ];
    let row = |kind: &str, id: Value, v: Value| {
        format!("{}||{v}|", json!({"type": kind, "id": id.to_string()}))
    };
    let safe = |name: &str, zone: f64, state: Value| {
        let layer = json!({"layerId": 1, "isOpen": true, "content": table(zone)});
        let v = json!({"ruleState": state, "ruleContext": {"unit": "mil", "isForAll": "ALL", "safeSpacing": [layer]}});
        row("RULE", json!(["RULE", "SAFE", name]), v)
    };
    let copper = |name: &str, state: Value| {
        let pads = json!({"isOpen": true, "content": [{"layerId": 1, "connType": "DIVERGENCE", "spoWidth": 10, "spoSpac": 10, "spoAng": 90}]});
        let v = json!({"ruleState": state, "ruleContext": {"unit": "mil", "sglPad": pads, "mulPad": pads}});
        row("RULE", json!(["RULE", "COPPER", name]), v)
    };
    let new = vec![
        safe("safeClearance", 10.0, json!("DEFAULT")),
        safe("Copper_copperRegion", 10.0, json!(0)),
        safe("Copper_Near", 4.0, json!(0)),
        copper("copperRegion", json!("DEFAULT")),
        copper("Near", json!(0)),
        row(
            "RULE_SELECTOR",
            json!(["RULE_SELECTOR", ["NET", "MID"]]),
            json!({"ruleOrder": 4, "ruleKeyValue": {"COPPER": "Near"}, "copperValue": {"COPPER": "Copper_Near"}}),
        ),
    ];
    [old.iter().map(Value::to_string).collect(), new]
}

fn board() -> Drawing {
    let part = |id: &'static str, x: i32, name: &str, unique: &str, nets: [&str; 2]| {
        let v = json!({"layerId": 1, "x": x, "y": 0, "angle": 0, "attrs": {"Unique ID": unique}});
        let name = json!({"parentId": id, "layerId": 3, "x": x, "y": 40, "key": "Designator", "value": name,
            "keyVisible": false, "valueVisible": true, "fontSize": 45, "strokeWidth": 6, "origin": "CENTER_MIDDLE", "angle": 0});
        let mut out = vec![thing("COMPONENT", id, v), thing("ATTR", format!("{id}n"), name)];
        for (key, value) in [("Device", "dR"), ("Footprint", "fR")] {
            let v = json!({"parentId": id, "layerId": 3, "key": key, "value": value, "keyVisible": false, "valueVisible": false});
            out.push(thing("ATTR", format!("{id}{key}"), v));
        }
        for (number, net) in ["1", "2"].iter().zip(nets) {
            let v = json!({"component": id, "num": number, "padId": format!("f{number}"), "padNet": net});
            out.push(thing("PAD_NET", "", v));
        }
        out
    };
    let square =
        |x: f64, y: f64, w: f64, h: f64| json!([x, y, "L", x + w, y, x + w, y + h, x, y + h, x, y]);
    let text = json!({"layerId": 3, "x": 100, "y": 100, "text": "Hi", "fontFamily": "Arial", "fontSize": 50,
        "strokeWidth": 5, "origin": "LEFT_BOTTOM", "angle": 0});
    let picture = json!({"layerId": 4, "startX": 300, "startY": 100, "width": 20, "height": 10, "angle": 0,
        "mirror": false, "path": [square(0.0, 0.0, 20.0, 10.0), square(4.0, 4.0, 2.0, 2.0)]});
    let layer = |id: i32, kind: &str, name: &str| {
        thing(
            "LAYER",
            "",
            json!({"layerId": id, "layerType": kind, "layerName": name, "use": true, "flags": 3}),
        )
    };
    let net = |name: &str| thing("NET", "", json!({"name": name}));
    let things = vec![
        vec![
            layer(1, "TOP", "Top Layer"),
            layer(2, "BOTTOM", "Bottom Layer"),
            net("GND"),
            net("MID"),
        ],
        part("b1", 0, "R1", "gge1", ["GND", "MID"]),
        part("b2", 200, "R2", "gge2", ["MID", ""]),
        vec![
            thing(
                "LINE",
                "t1",
                json!({"netName": "MID", "layerId": 1, "startX": 30, "startY": 0, "endX": 170, "endY": 0, "width": 10}),
            ),
            thing(
                "POLY",
                "o1",
                json!({"layerId": 11, "width": 10, "path": square(-100.0, -200.0, 500.0, 400.0)}),
            ),
            thing(
                "POUR",
                "a1",
                json!({"netName": "GND", "layerId": 2, "width": 0.2, "name": "Ground", "order": 1,
                "path": [square(-50.0, -150.0, 300.0, 100.0)], "pourType": {"pourType": "SOLID", "fineness": 8}}),
            ),
            thing("STRING", "x1", text),
            thing("IMAGE", "i1", picture),
        ],
    ];
    let about = json!({"title": "Board", "board": "B"});
    Drawing { lines: rules(), ..Drawing::of(["PCB"; 2], "P", about, things.concat()) }
}

/// The copper that was poured, in tenths of the usual unit and with y down as in the files.
fn poured() -> Value {
    json!([[-5, -15, "L", 25, -15, 25, -5, -5, -5, -5, -15]])
}

/// The letters of a text, as two squares.
fn letters() -> Value {
    json!([[0, 0, "L", 1, 0, 1, 3, 0, 3, 0, 0], [2, 0, "L", 3, 0, 3, 3, 2, 3, 2, 0]])
}

fn zip(files: &[(String, String)]) -> Vec<u8> {
    let how = zip::write::SimpleFileOptions::default();
    let how = how.compression_method(zip::CompressionMethod::Stored);
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in files {
        out.start_file(name.as_str(), how).unwrap();
        out.write_all(content.as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn old_project() -> Vec<u8> {
    let about = json!({
        "config": {"title": "Test"},
        "schematics": {"S": {"name": "Schematic", "sheets": [{"name": "Main", "id": 1}]}},
        "pcbs": {"P": "Board"},
        "boards": {"Both": {"schematic": "S", "pcb": "P"}},
        "devices": devices(),
        "symbols": {"sR": {"title": "R", "type": 2}, "sG": {"title": "Gates", "type": 2}, "sP": {"title": "Ground", "type": 18}},
        "footprints": {"fR": {"title": "R0603"}, "fS": {"title": "R0603"}},
    });
    let copper =
        [json!(["DOCTYPE", "POURED", "1.1"]), json!(["POURED", "q1", "a1", 0, 1, poured()])];
    let font = json!(["FONT", "Hi", "Arial", 5, 0, 0, 0, 0, 0, 30, 30, letters()]);
    let font = [json!(["DOCTYPE", "FONT", "1.1"]), font];
    let mut files = vec![
        ("project.json".to_owned(), about.to_string()),
        ("SHEET/S/1.esch".to_owned(), sheet().old()),
        ("PCB/P.epcb".to_owned(), board().old()),
        // The names of these are `P_0` in base 64.
        ("POUR/UF8w.ecop".to_owned(), lines(copper.iter().map(Value::to_string))),
        ("FONT/UF8w.efon".to_owned(), lines(font.iter().map(Value::to_string))),
    ];
    files.extend(symbols().iter().map(|d| (format!("SYMBOL/{}.esym", d.id), d.old())));
    files.extend(["fR", "fS"].map(|id| (format!("FOOTPRINT/{id}.efoo"), footprint(id).old())));
    zip(&files)
}

/// Devices, symbols and footprints in version 3.
fn new_parts() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (id, about) in devices().as_object().unwrap() {
        let d = Drawing::of(["", "DEVICE"], "", about.clone(), Vec::new());
        out.push(d.new().replace("\"uuid\":\"\"", &format!("\"uuid\":\"{id}\"")));
    }
    out.extend(symbols().iter().map(Drawing::new));
    out.extend(["fR", "fS"].map(|id| footprint(id).new()));
    out
}

fn new_project() -> Vec<u8> {
    let plain = |kind, id, about| Drawing::of(["", kind], id, about, Vec::new());
    let mut all = vec![
        plain("BOARD", "B", json!({"title": "Both"})).new(),
        plain("SCH", "S", json!({"title": "Schematic", "board": "B"})).new(),
        sheet().new(),
    ];
    let mut board = board();
    let fill = json!({"pourId": "a1", "pourFill": [{"id": "q1", "strokeWidth": 0, "fill": true, "path": poured()}]});
    board.things.push(thing("POURED", "", fill));
    let font = json!({"text": "Hi", "fontFamily": "Arial", "fontSize": 5, "bold": false, "italic": false, "width": 30, "height": 30, "path": letters()});
    board.things.push(thing("FONT", "", font));
    all.push(board.new());
    all.extend(new_parts());
    let list = json!({"title": "Test"}).to_string();
    zip(&[("project2.json".into(), list), ("Test.epru".into(), all.join("\n"))])
}

/// The pins of each net, for nets with a name of their own.
fn nets(i: &Import) -> BTreeMap<String, String> {
    let circuit = i.circuit().expect("it can be read");
    let mut all: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in &circuit.components {
        for t in c.terminals.iter().filter(|t| !t.net.contains('(')) {
            all.entry(t.net.clone()).or_default().push(format!("{}.{}", c.reference, t.number));
        }
    }
    all.values_mut().for_each(|p| p.sort());
    all.into_iter().map(|(n, p)| (n, p.join(" "))).collect()
}

#[test]
fn projects() {
    let all = [old_project(), new_project()].map(|data| {
        assert!(crate::has_design(&data) && crate::is_archive(&data));
        crate::import("Test", &data).unwrap()
    });
    let i = &all[0];
    let expected = [("/MID", "R1.2 R2.1"), ("GND", "R1.1")].map(|(a, b)| (a.into(), b.into()));
    assert_eq!(nets(i), BTreeMap::from(expected));
    let b = i.board.as_ref().unwrap();
    assert_eq!(b.nets, ["", "/MID", "GND", "unconnected-(R2-N2-Pad2)"]);
    let [first, second] = &b.footprints[..] else { panic!() };
    let mil = |x: i32, y: i32| pt(x * 25_400, -y * 25_400);
    assert_eq!(second.position - first.position, mil(200, 0));
    assert!(first.path.is_some() && first.path != second.path);
    // The copper is as it was poured, up to what goes off the edge.
    let zone = &b.zones[0];
    let copper = zone.fills[0].1.iter().map(|p| p.x);
    let wide = copper.clone().max().unwrap() - copper.min().unwrap();
    assert_eq!((zone.fills.len(), wide), (1, 300 * 25_400 + 2 * (101_600 - 4_000)));

    // Letters of another font are drawings, and a logo on the back reaches to the left. Both start at
    // the top.
    assert_eq!(b.groups, ["Hi", "Picture"]);
    let bounds = |group: usize, layer: Layer| {
        let own = b.drawings.iter().filter(|d| d.group == Some(group));
        let corners = own.flat_map(|d| match &d.geometry {
            Geometry::Polygon(c) if d.layers.contains(layer) => c.points().to_vec(),
            other => panic!("{other:?}"),
        });
        let corners: Vec<Pt> = corners.map(|p| p - first.position).collect();
        let r = ecad_geom::Rect::of(corners);
        (r.min, r.max)
    };
    assert_eq!(bounds(0, Layer::F_SILK), (mil(100, 130), mil(130, 100)));
    assert_eq!(bounds(1, Layer::B_SILK), (mil(280, 100), mil(300, 90)));

    let [old, new] = all.each_ref().map(|i| i.write().files);
    let rules = std::str::from_utf8(&old[std::path::Path::new("Test.kicad_dru")]).unwrap();
    assert!(rules.contains("Near: copper areas") && rules.contains("0.1016mm"), "{rules}");
    for (name, content) in &old {
        let same = new.get(name).is_some_and(|c| c == content);
        let text = |c: &Vec<u8>| String::from_utf8_lossy(c).into_owned();
        let new = new.get(name).map(text).unwrap_or_default();
        assert!(same, "{}: {}\nand {new}", name.display(), text(content));
    }
}

fn read(data: &[u8]) -> Library {
    crate::import_library(data).expect("it has parts")
}

/// The symbols with their fields for the designator, the value and the footprint.
fn names(l: &Library) -> Vec<[&str; 4]> {
    let field = |i: usize, s: &'static str| (i, s);
    let own = [field(0, "Reference"), field(1, "Value"), field(2, "Footprint")];
    let mut out = Vec::new();
    for s in &l.symbols {
        let [a, b, c] = own.map(|(i, name)| {
            assert_eq!(s.fields[i].name, name);
            s.fields[i].value.as_str()
        });
        out.push([s.name.as_str(), a, b, c]);
    }
    out
}

#[test]
fn libraries() {
    let parts = json!({"devices": devices()}).to_string();
    let mut old = vec![("device.json".to_owned(), parts)];
    old.extend(symbols().iter().map(|d| (format!("SYMBOL/{}.esym", d.id), d.old())));
    old.extend(["fR", "fS"].map(|id| (format!("FOOTPRINT/{id}.efoo"), footprint(id).old())));
    let list = ("device2.json".to_owned(), "{}".to_owned());
    let new = [list, ("Parts.elibu".to_owned(), new_parts().join("\n"))];
    // Every part one can buy is a symbol, and so are symbols that belong to none. Projects have
    // the same parts.
    for data in [zip(&old), zip(&new), old_project(), new_project()] {
        let l = read(&data);
        assert_eq!(l.source, "EasyEDA Pro");
        let expected = [
            ["Gates", "U", "Gates", ""],
            ["RC0603", "R", "1k", "R0603"],
            ["Test point", "TP", "Test point", "R0603"],
        ];
        assert_eq!(names(&l), expected);
        // Both have the same footprint, though it is in the file twice.
        assert_eq!(l.board.footprints.len(), 1);
        let bom: Vec<bool> = l.symbols.iter().map(|s| s.not_in_bom).collect();
        assert_eq!((bom, l.symbols[0].units), (vec![false, false, true], 2));
        let more: Vec<_> = l.symbols[1].fields[4..].iter().map(|f| f.value.as_str()).collect();
        assert_eq!(more, ["A resistor", "1%"]);
        let pins = l.symbols[1].items.iter().filter_map(|i| match &i.thing {
            SymbolThing::Pin(p) => Some((p.number.as_str(), p.at.x)),
            _ => None,
        });
        assert_eq!(pins.collect::<Vec<_>>(), [("1", -5_080_000), ("2", 5_080_000)]);
    }
    assert!(!crate::has_design(&zip(&old)) && !crate::has_design(&zip(&new)));
}

#[test]
fn single_parts() {
    for data in [footprint("fR").old(), footprint("fR").new()] {
        let l = read(data.as_bytes());
        assert_eq!((l.symbols.len(), l.board.footprints[0].name.as_str()), (0, "R0603"));
        assert!(!crate::is_archive(data.as_bytes()) && !crate::has_design(data.as_bytes()));
    }
    for data in [symbols()[0].old(), symbols()[0].new()] {
        let l = read(data.as_bytes());
        assert_eq!((names(&l), l.board.footprints.len()), (vec![["R", "U", "R", ""]], 0));
    }
    // A zip of single parts is one that somebody made.
    let one = [("a.efoo".to_owned(), footprint("fR").old())];
    assert!(!crate::is_archive(&zip(&one)));
    assert_eq!(read(&zip(&one)).board.footprints.len(), 1);
}
