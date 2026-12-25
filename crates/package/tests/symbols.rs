//! Tables of pins as people paste them, and the symbols that come out.

use ecad_library::{Libraries, Places};
use ecad_package::{Kind, Pin, PinTable, Side, Symbol};
use ecad_sexpr::Doc;
use std::collections::{BTreeMap, HashMap};

/// Number, name and kind of each pin.
fn read(text: &str) -> Vec<(String, String, Kind)> {
    pins(&PinTable::read(text, 0))
}

fn pins(table: &PinTable) -> Vec<(String, String, Kind)> {
    table.pins.iter().map(|p| (p.number.clone(), p.name.clone(), p.kind)).collect()
}

fn list(all: &[(&str, &str, Kind)]) -> Vec<(String, String, Kind)> {
    all.iter().map(|(a, b, k)| ((*a).to_owned(), (*b).to_owned(), *k)).collect()
}

#[test]
fn tables_of_spreadsheets() {
    let wanted = list(&[
        ("1", "VIN", Kind::PowerIn),
        ("2", "GND", Kind::PowerIn),
        ("3", "EN", Kind::Input),
        ("4", "FB", Kind::Input),
        ("5", "SW", Kind::Output),
    ]);
    let tabs = "Pin\tName\tType\tDescription\n1\tVIN\tPower\tInput supply\n2\tGND\tGround\tGround\n\
                3\tEN\tInput\tHigh turns it on\n4\tFB\tI\tFeedback\n5\tSW\tO\tSwitch node";
    assert_eq!(read(tabs), wanted);
    let csv = "No.,Name,Description,I/O\n1,VIN,\"Input supply, 4 V to 36 V\",P\n2,GND,Ground,G\n\
               3,EN,High turns it on,I\n4,FB,Feedback,I\n5,SW,Switch node,O";
    assert_eq!(read(csv), wanted);
    let markdown = "| Name | Pin | Type |\n|---|---|---|\n| VIN | 1 | PWR |\n| GND | 2 | PWR |\n\
                    | EN | 3 | Digital input |\n| FB | 4 | Analog input |\n| SW | 5 | Output |";
    assert_eq!(read(markdown), wanted);
    let wide = "VIN    1    P   Input supply\nGND    2    G   Ground\nEN     3    I   Turns it on\n\
                FB     4    I   Feedback\nSW     5    O   Switch node";
    assert_eq!(read(wide), wanted);
}

#[test]
fn text_out_of_a_pdf() {
    let numbers_first = "PIN DESCRIPTION\nNO. NAME I/O\n1 BOOT O A bootstrap capacitor is required between BOOT and PH.\n\
        2 VIN I Input supply voltage, 3.5 V to 28 V.\n3 EN I Enable pin.\n7 GND – Ground.\n5, 6 NC - Not connected";
    let table = PinTable::read(numbers_first, 0);
    let names: Vec<_> = table.pins.iter().map(|p| (p.number.as_str(), p.name.as_str())).collect();
    let wanted = [("1", "BOOT"), ("2", "VIN"), ("3", "EN"), ("7", "GND"), ("5", "NC"), ("6", "NC")];
    assert_eq!(names, wanted);
    assert_eq!(table.pins[5].kind, Kind::NoConnect);
    assert_eq!(table.pins[1].description, "Input supply voltage, 3.5 V to 28 V.");
    assert_eq!(table.pins[3].description, "Ground.");
    assert_eq!(table.pins[1].kind, Kind::PowerIn);
    // The headings of the columns.
    assert_eq!(table.left_out.len(), 1);
    let name_first =
        "OUT1 1 O Output 1\nIN1- 2 I Inverting input 1\nIN1+ 3 I Input 1\nVCC- 4 — Negative supply";
    let wanted = list(&[
        ("1", "OUT1", Kind::Output),
        ("2", "IN1-", Kind::Input),
        ("3", "IN1+", Kind::Input),
        ("4", "VCC-", Kind::PowerIn),
    ]);
    assert_eq!(read(name_first), wanted);
}

#[test]
fn balls_and_names_that_look_like_them() {
    let balls = "A1 PA0 I/O\nA2 PA1 I/O\nB1 VDD P\nB2, C1 VSS P\nC2 D7 I/O";
    let names: Vec<_> = read(balls).into_iter().map(|(n, name, _)| format!("{n}={name}")).collect();
    assert_eq!(names, ["A1=PA0", "A2=PA1", "B1=VDD", "B2=VSS", "C1=VSS", "C2=D7"]);
    let ports = "PA0 10 I/O\nPA1 11 I/O\nA0 12 I\nVDD 13 P";
    let names: Vec<_> = read(ports).into_iter().map(|(n, name, _)| format!("{n}={name}")).collect();
    assert_eq!(names, ["10=PA0", "11=PA1", "12=A0", "13=VDD"]);
}

#[test]
fn several_packages_in_one_table() {
    let text = "Name\tSOIC\tQFN\tType\nVCC\t8\t7\tP\nGND\t4\t3, EP\tP\nWAKE\t-\t5\tI";
    let table = PinTable::read(text, 1);
    assert_eq!(table.packages, ["SOIC", "QFN"]);
    let numbers: Vec<_> = table.pins.iter().map(|p| p.number.as_str()).collect();
    assert_eq!(numbers, ["7", "3", "EP", "5"]);
    let table = PinTable::read(text, 0);
    assert_eq!(table.pins.len(), 2);
    assert!(table.left_out.is_empty());
}

#[test]
fn ranges_and_lines_that_go_on() {
    let text = "1-3\tVOUT\tPower output\tThe output\n\t\t\tof the regulator\nA4–A6\tGND\tG\tGround";
    let table = PinTable::read(text, 0);
    let numbers: Vec<_> = table.pins.iter().map(|p| p.number.as_str()).collect();
    assert_eq!(numbers, ["1", "2", "3", "A4", "A5", "A6"]);
    assert_eq!(read("1 EN I\n2 - 4 VOUT O\n5 GND G").len(), 5);
    assert_eq!(table.pins[2].description, "The output of the regulator");
    assert_eq!(table.pins[2].kind, Kind::PowerOut);
}

#[test]
fn names_as_kicad_writes_them() {
    let name = |n| Pin::new("1", n).name;
    assert_eq!(name("/RESET"), "~{RESET}");
    assert_eq!(name("CS#"), "~{CS}");
    assert_eq!(name("nCS"), "~{CS}");
    assert_eq!(name("nc"), "nc");
    assert_eq!(name("R/W"), "R/W");
    let port = Pin::new("30", "PA9/USART1_TX/TIM1_CH2");
    assert_eq!((port.name.as_str(), port.alternates.len()), ("PA9", 2));
    assert_eq!(Pin::new("1", "AGND").side, Some(Side::Bottom));
    assert_eq!(Pin::new("1", "V+").side, Some(Side::Top));
}

#[test]
fn what_is_wrong_is_said() {
    let twice = Symbol {
        name: "X".to_owned(),
        pins: vec![Pin::new("5", "VCC"), Pin::new("5", "OUT")],
        ..Symbol::default()
    };
    assert_eq!(
        twice.make().unwrap_err().to_string(),
        "Pin 5 is there twice, as 'VCC' and as 'OUT'"
    );
    assert!(Symbol::default().make().is_err());
}

/// Unit, number, name, kind, place, and whether it is hidden.
type PinOf = (u32, String, String, String, (i64, i64), bool);

fn pins_of(doc: &Doc) -> Vec<PinOf> {
    let root = doc.find(doc.root(), "symbol").unwrap();
    let mut out = Vec::new();
    for (unit, part) in doc.find_all(root, "symbol").enumerate() {
        for pin in doc.find_all(part, "pin") {
            let text = |h| doc.text(doc.arg(doc.find(pin, h).unwrap(), 0).unwrap()).into_owned();
            let at = doc.find(pin, "at").unwrap();
            let at = |i| (doc.raw(doc.arg(at, i).unwrap()).parse::<f64>().unwrap() * 100.0) as i64;
            let kind = doc.raw(doc.arg(pin, 0).unwrap()).to_owned();
            let hidden = doc.find(pin, "hide").is_some();
            out.push((unit as u32, text("number"), text("name"), kind, (at(0), at(1)), hidden));
        }
    }
    out
}

/// Every part of the library, written as a table and made again: each pin has to be there, on the
/// grid, and connected to nothing but supplies of the same name.
#[test]
fn all_parts_of_the_library_can_be_made() {
    let places = Places { built_in: true, ..Places::default() };
    let mut made = 0;
    let (mut same, mut all) = (0, 0);
    for library in Libraries::with(&places).symbols {
        let digits = library.name.bytes().map(usize::from).sum::<usize>();
        // Some of them in builds without optimization, which are slow.
        if digits % 6 != 0 || library.name.starts_with("Connector") {
            continue;
        }
        let symbols = library.read_symbols().unwrap();
        for name in symbols.names() {
            let info = symbols.info(name).unwrap();
            if info.based_on.is_some() || info.is_power {
                continue;
            }
            let theirs = pins_of(&symbols.symbol(name).unwrap().doc);
            let mut table = String::new();
            let mut wanted: BTreeMap<String, String> = BTreeMap::new();
            let mut kinds = HashMap::new();
            for (_, number, name, kind, ..) in &theirs {
                let is_table = name.chars().any(char::is_alphanumeric);
                let is_table = is_table && !number.contains(['[', '-', ' ']) && name.trim() == name;
                if is_table
                    && !wanted.contains_key(number)
                    && number.bytes().any(|b| b.is_ascii_digit())
                {
                    table += &format!("{number}\t{name}\n");
                    wanted.insert(number.clone(), name.clone());
                    kinds.insert(number.clone(), kind.clone());
                }
            }
            // Fewer do not show what a column is.
            if wanted.len() < 5 {
                continue;
            }
            let read = PinTable::read(&table, 0);
            let id = format!("{}:{name}", library.name);
            assert_eq!(read.pins.len(), wanted.len(), "{id}: {:?}\n{table}", read.left_out);
            let symbol = Symbol { name: name.to_owned(), pins: read.pins, ..Symbol::default() };
            let ours = pins_of(&Doc::parse(symbol.make().unwrap().text).unwrap());
            assert_eq!(ours.len(), wanted.len(), "{id}");
            let mut at = HashMap::new();
            for (unit, number, name, kind, place, hidden) in ours {
                assert!(wanted.contains_key(&number), "{id}: {number}");
                assert!(place.0 % 254 == 0 && place.1 % 254 == 0, "{id}: {name} at {place:?}");
                let other = at.entry((unit, place)).or_insert_with(|| name.clone());
                assert_eq!(*other, name, "{id} at {place:?}");
                if !hidden && kinds[&number] != "unspecified" {
                    all += 1;
                    same += usize::from(kinds[&number] == kind);
                }
            }
            made += 1;
        }
    }
    println!("{made} parts, {same} of {all} kinds follow from the name");
    assert!(made > 300, "only {made} parts");
}

#[test]
fn the_metal_area_below_goes_with_the_grounds() {
    for name in ["PowerPAD", "Thermal Pad", "EP", "Exposed pad"] {
        assert_eq!(Pin::new("9", name).side, Some(Side::Bottom), "{name}");
    }
}
