//! Pages that are written here, laid out as data sheets lay them out.

use crate::make::{names, parts as ready};
use crate::part::{Sure, read};
use crate::{Page, Rule, Word, outline};
use ecad_package::{Density, Form, Kind};

fn write(page: &mut Page, x: f64, y: f64, size: f64, text: &str) {
    let mut from = x;
    for t in text.split(' ') {
        let wide = 0.5 * size * t.chars().count() as f64;
        let word = Word {
            text: t.to_owned(),
            from,
            to: from + wide,
            base: y,
            size,
            turns: 0,
            has_bar: false,
        };
        page.words.push(word);
        from += wide + 0.28 * size;
    }
}

fn page() -> Page {
    Page { size: (612.0, 792.0), ..Page::default() }
}

/// Cells with lines around them.
fn table(page: &mut Page, x: f64, y: f64, wide: &[f64], rows: &[&[&str]]) {
    let (step, all) = (14.0, wide.iter().sum::<f64>());
    for r in 0..=rows.len() {
        page.across.push(Rule { at: y + step * r as f64, from: x, to: x + all });
    }
    let mut at = x;
    for c in 0..=wide.len() {
        page.down.push(Rule { at, from: y, to: y + step * rows.len() as f64 });
        for (r, row) in rows.iter().enumerate() {
            if let Some(text) = row.get(c).filter(|t| !t.is_empty()) {
                write(page, at + 3.0, y + step * r as f64 + 10.0, 8.0, text);
            }
        }
        at += wide.get(c).unwrap_or(&0.0);
    }
}

/// A part from above, with pins at the left and the right.
fn drawing(page: &mut Page, title: &str, names: &[&str]) {
    let half = names.len() / 2;
    write(page, 250.0, 100.0, 8.0, title);
    for (i, name) in names.iter().enumerate() {
        let is_left = i < half;
        let row = if is_left { i } else { names.len() - 1 - i };
        let y = 130.0 + 14.0 * row as f64;
        let number = (i + 1).to_string();
        write(page, if is_left { 252.0 } else { 312.0 }, y, 7.0, &number);
        let wide = 3.5 * name.len() as f64;
        write(page, if is_left { 240.0 - wide } else { 330.0 }, y, 7.0, name);
    }
}

const NAMES: [&str; 8] = ["VDD", "IN+", "IN-", "EN", "GND", "OUT", "NC", "SW"];

fn first_page(rows: &[&[&str]]) -> Page {
    let mut p = page();
    write(&mut p, 60.0, 40.0, 14.0, "XYZ1234");
    drawing(&mut p, "XYZ1234 (8 LD SOIC) TOP VIEW", &NAMES);
    table(&mut p, 60.0, 400.0, &[60.0, 80.0, 60.0, 250.0], rows);
    p
}

const ROWS: [&[&str]; 9] = [
    &["PIN", "NAME", "TYPE", "DESCRIPTION"],
    &["1", "VDD", "P", "Supply"],
    &["2", "IN+", "I", "Input"],
    &["3", "IN-", "I", "Input"],
    &["4", "EN", "I", "Switches the part on"],
    &["5", "GND", "G", "Ground"],
    &["6", "OUT", "O", "Output"],
    &["7", "NC", "-", "Not connected"],
    &["8", "SW", "I/O", "Switch"],
];

#[test]
fn table_and_drawing_agree() {
    let all = read(&[first_page(&ROWS)]);
    assert_eq!(all.len(), 1);
    assert!(all[0].is_sure(), "{:?}", all[0].pins);
    assert_eq!(all[0].sides, Some([4, 0, 4, 0]));
    let kinds: Vec<Kind> = all[0].pins.iter().map(|(p, _)| p.kind).collect();
    let (i, p) = (Kind::Input, Kind::PowerIn);
    assert_eq!(kinds, [p, i, i, i, p, Kind::Output, Kind::NoConnect, Kind::Both]);
}

#[test]
fn a_swapped_pair_is_seen() {
    let mut rows = ROWS;
    rows[2] = &["2", "IN-", "I", "Input"];
    rows[3] = &["3", "IN+", "I", "Input"];
    let all = read(&[first_page(&rows)]);
    let differ: Vec<&str> = all[0]
        .pins
        .iter()
        .filter(|(_, s)| matches!(s, Sure::Differ(_)))
        .map(|(p, _)| p.number.as_str())
        .collect();
    assert_eq!(differ, ["2", "3"]);
}

#[test]
fn names_without_numbers_are_a_check_too() {
    let mut p = page();
    drawing(&mut p, "(8 LD SOIC) TOP VIEW", &NAMES);
    let rows: [&[&str]; 7] = [
        &["SYMBOL", "DESCRIPTION"],
        &["VDD", "Supply"],
        &["IN+, IN-", "Inputs"],
        &["EN", "Input that switches the part on"],
        &["GND", "Ground"],
        &["OUT", "Output"],
        &["SWITCH", "Something else"],
    ];
    table(&mut p, 60.0, 400.0, &[60.0, 250.0], &rows);
    let all = read(&[p]);
    let sure = |n: usize| all[0].pins[n].1.clone();
    assert_eq!(sure(2), Sure::Named);
    assert_eq!(all[0].pins[2].0.name, "IN-");
    assert_eq!(all[0].pins[3].0.kind, Kind::Input);
    // `SWITCH` is not `SW`.
    assert_eq!(sure(7), Sure::OnlyDrawing);
    assert_eq!(all[0].pins.iter().filter(|(_, s)| *s == Sure::Named).count(), 7);
}

const SIZES: [&[&str]; 11] = [
    &["SYMBOL", "MILLIMETERS", "MILLIMETERS", "MILLIMETERS"],
    &["SYMBOL", "MIN", "NOM", "MAX"],
    &["A", "1.35", "1.55", "1.75"],
    &["A1", "0.10", "-", "0.25"],
    &["b", "0.31", "0.41", "0.51"],
    &["c", "0.17", "-", "0.25"],
    &["D", "4.80", "4.90", "5.00"],
    &["E", "5.80", "6.00", "6.20"],
    &["E1", "3.80", "3.90", "4.00"],
    &["e", "-", "1.27 BSC", "-"],
    &["L", "0.40", "-", "1.27"],
];

fn sizes_page(rows: &[&[&str]]) -> Page {
    let mut p = page();
    write(&mut p, 60.0, 60.0, 10.0, "8 LEAD SMALL OUTLINE PLASTIC PACKAGE (SOIC)");
    table(&mut p, 300.0, 100.0, &[60.0, 60.0, 60.0, 60.0], rows);
    p
}

#[test]
fn sizes_by_their_letters() {
    let all = outline::read(&[sizes_page(&SIZES)]);
    assert_eq!(all.len(), 1);
    let o = &all[0];
    assert_eq!((o.family.as_str(), o.pins, o.form), ("SOIC", 8, Form::TwoSides));
    assert_eq!(o.doubts, Vec::<String>::new());
    let nominal = |key: &str| o.sizes[key].iter().map(|s| s.nominal).collect::<Vec<_>>();
    assert_eq!(nominal("body"), [3.9, 4.9]);
    assert_eq!(nominal("span"), [6.0]);
    assert_eq!(nominal("pitch"), [1.27]);
}

#[test]
fn sizes_that_do_not_fit_are_told() {
    let mut rows = SIZES;
    rows[6] = &["D", "2.80", "2.90", "3.00"];
    let all = outline::read(&[sizes_page(&rows)]);
    assert!(all[0].doubts.iter().any(|d| d.contains("don't fit")), "{:?}", all[0].doubts);
}

#[test]
fn from_the_sheet_to_a_part() {
    let pages = [first_page(&ROWS), sizes_page(&SIZES)];
    assert_eq!(names(&pages), ["XYZ1234"]);
    let all = ready(&pages, Density::default());
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].open, Vec::<String>::new());
    let footprint = all[0].footprint.as_ref().expect("its sizes are there");
    assert_eq!(footprint.name, "SOIC-8_3.9x4.9mm_P1.27mm");
    assert!(footprint.text.contains("\"Body\""), "it has a body for the 3D view");
    assert!(footprint.text.contains("F.CrtYd"), "it has a courtyard");
    assert!(all[0].symbol.text.contains("SOIC-8_3.9x4.9mm_P1.27mm"));
}

/// The number and the text of an arrow.
fn arrow(page: &mut Page, x: f64, y: f64, text: &str) {
    write(page, x, y, 7.0, text);
}

#[test]
fn sizes_at_arrows() {
    let mut p = page();
    write(&mut p, 60.0, 60.0, 10.0, "12 LEAD DUAL FLAT NO-LEAD PLASTIC PACKAGE");
    arrow(&mut p, 150.0, 130.0, "4.00");
    arrow(&mut p, 230.0, 200.0, "3.00");
    write(&mut p, 150.0, 260.0, 7.0, "TOP VIEW");
    arrow(&mut p, 400.0, 110.0, "3.30 +0.10/-0.15");
    arrow(&mut p, 400.0, 125.0, "2X 2.50");
    arrow(&mut p, 400.0, 140.0, "10X 0.50");
    arrow(&mut p, 500.0, 160.0, "12 X 0.40 ±0.10");
    arrow(&mut p, 500.0, 200.0, "1.70 +0.10/-0.15");
    arrow(&mut p, 500.0, 240.0, "12 X 0.23 +0.07/-0.05");
    write(&mut p, 420.0, 260.0, 7.0, "BOTTOM VIEW");
    arrow(&mut p, 380.0, 350.0, "1.00 MAX");
    write(&mut p, 420.0, 390.0, 7.0, "SIDE VIEW");
    let all = outline::read(&[p]);
    let o = &all[0];
    assert_eq!(o.doubts, Vec::<String>::new());
    let nominal = |key: &str| o.sizes[key].iter().map(|s| s.nominal).collect::<Vec<_>>();
    assert_eq!(nominal("body"), [3.0, 4.0]);
    assert_eq!(nominal("pad"), [1.7, 3.3]);
    assert_eq!(nominal("width"), [0.23]);
    assert_eq!(nominal("lead"), [0.4]);
    assert_eq!(nominal("height"), [1.0]);
}

/// The form of Japanese makers: a code above, and letters with sizes at the right.
fn coded(code: &str, along: &str) -> Page {
    let mut p = page();
    write(&mut p, 60.0, 60.0, 5.0, "JEITA Package Code");
    write(&mut p, 60.0, 67.0, 5.0, code);
    write(&mut p, 450.0, 200.0, 5.0, "Reference");
    write(&mut p, 455.0, 205.0, 5.0, "Symbol");
    for (x, text) in [(480.0, "Min"), (500.0, "Nom"), (520.0, "Max")] {
        write(&mut p, x, 207.0, 5.0, text);
    }
    let rows = [
        ("D", "", ["", along, "9.05"]),
        ("E", "", ["", "3.95", ""]),
        ("A", "1", ["0.10", "0.14", "0.25"]),
        ("A", "", ["", "", "1.75"]),
        ("b", "p", ["0.34", "0.40", "0.46"]),
        ("c", "", ["0.15", "0.20", "0.25"]),
        ("H", "E", ["5.80", "6.10", "6.20"]),
        ("e", "", ["", "1.27", ""]),
        ("L", "", ["0.40", "0.60", "1.27"]),
    ];
    for (i, (big, small, sizes)) in rows.iter().enumerate() {
        let y = 217.0 + 9.0 * i as f64;
        write(&mut p, 458.0, y, 5.0, big);
        if !small.is_empty() {
            write(&mut p, 461.0, y + 1.5, 3.0, small);
        }
        for (x, text) in [480.0, 500.0, 520.0].iter().zip(sizes) {
            if !text.is_empty() {
                write(&mut p, *x, y, 5.0, text);
            }
        }
    }
    p
}

#[test]
fn a_code_checks_the_sizes_beside_it() {
    let all = outline::read(&[coded("P-SOP14-3.95x8.65-1.27", "8.65")]);
    assert_eq!((all.len(), all[0].pins, all[0].form), (1, 14, Form::TwoSides));
    assert_eq!(all[0].doubts, Vec::<String>::new());
    assert_eq!(all[0].sizes["span"][0].nominal, 6.1);
    assert_eq!(all[0].sizes["width"][0].max, 0.46);
    let wrong = outline::read(&[coded("P-SOP14-3.95x9.9-1.27", "8.65")]);
    assert_eq!(wrong[0].doubts.len(), 1, "{:?}", wrong[0].doubts);
}

#[test]
fn a_standard_gives_the_sizes_of_a_named_package() {
    let find = crate::standard::find;
    let one = find("TSSOP", 14).unwrap();
    assert_eq!(one.sizes["body"][1].nominal, 5.0);
    assert!(one.doubts[0].contains("MO-153"));
    // Narrow or wide: the name does not say.
    assert_eq!(find("SOIC", 16), None);
}

/// Controllers have a column for each package, and one for each kind of use.
#[test]
fn a_table_for_two_packages() {
    let mut p = page();
    table(
        &mut p,
        40.0,
        60.0,
        &[50.0, 50.0, 80.0, 60.0, 120.0],
        &[
            &["LQFP32", "QFN4", "Power, Clock", "I/O ports", "Timers"],
            &["1", "1", "-", "P400", "GTIOC1A/AGTIO1"],
            &["2", "-", "XTAL", "P37", "TS3"],
            &["3", "2", "VCC", "-", "-"],
            &["4", "3", "VSS", "-", "-"],
            &["5", "4", "-", "P15", "-"],
        ],
    );
    let (lists, _) = crate::pins::read(&[p]);
    let names = |i: usize| -> Vec<String> {
        lists[i].pins.iter().map(|p| format!("{} {}", p.number, p.name)).collect()
    };
    assert_eq!(lists.len(), 2);
    assert_eq!(names(0), ["1 P400", "2 P37", "3 VCC", "4 VSS", "5 P15"]);
    assert_eq!(names(1), ["1 P400", "2 VCC", "3 VSS", "4 P15"]);
    assert_eq!(lists[0].pins[0].others, ["GTIOC1A", "AGTIO1"]);
    assert_eq!(lists[0].pins[1].others, ["XTAL", "TS3"]);
}

/// A part with balls: letters at the left, numbers below, and what it is in the empty middle.
#[test]
fn a_grid_of_balls() {
    let mut p = page();
    write(&mut p, 60.0, 40.0, 14.0, "XYZ1234");
    let names = |row: usize, column: usize| match (row, column) {
        (0, 0) => Some("VDD".to_owned()),
        (1, 1) | (1, 2) | (2, 1) | (2, 2) => None,
        // One name that goes over two lines.
        (3, 3) => Some("VDD_ USB".to_owned()),
        _ => Some(format!("P{row}0{column}")),
    };
    for i in 0..4 {
        let (x, y) = (200.0 + 50.0 * i as f64, 200.0 + 30.0 * i as f64);
        write(&mut p, 160.0, y, 8.0, ["A", "B", "C", "D"][i]);
        write(&mut p, x + 5.0, 320.0, 8.0, &(i + 1).to_string());
        for row in 0..4 {
            let Some(name) = names(row, i) else { continue };
            for (n, part) in name.split(' ').enumerate() {
                write(&mut p, x, 200.0 + 30.0 * row as f64 + 7.0 * n as f64, 6.0, part);
            }
        }
    }
    write(&mut p, 245.0, 245.0, 8.0, "XYZ1234 (12-Pin LFBGA)");
    let found = crate::pinout::all(&p, 1);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].pins.len(), 12, "{:?}", found[0].pins);
    assert_eq!(found[0].pins[11], ("D4".to_owned(), "VDD_USB".to_owned()));
    assert!(found[0].title.contains("12-Pin LFBGA"));
}

/// The form `ITEM DIMENSIONS`, with limits behind the sizes.
#[test]
fn sizes_with_their_limits_behind() {
    let mut p = page();
    write(&mut p, 100.0, 100.0, 8.0, "P-LFQFP100-14X20-0.65 PLQP0100JC-A");
    write(&mut p, 400.0, 300.0, 7.0, "ITEM DIMENSIONS");
    let rows = [
        ("D", "20.00±0.20"),
        ("E", "14.00±0.20"),
        ("HD", "22.00 ±0.20"),
        ("HE", "16.00±0.20"),
        ("A", "1.60 MAX."),
        ("A1", "0.10±0.05"),
        ("b", "0.32+0.08 -0.07"),
        ("c", "0.145"),
        ("Lp", "0.60±0.15"),
        ("e", "0.65"),
    ];
    for (i, (name, size)) in rows.iter().enumerate() {
        let y = 311.0 + 11.0 * i as f64;
        write(&mut p, 403.0, y, 7.0, name);
        write(&mut p, 420.0, y, 7.0, size);
    }
    let all = outline::read(&[p]);
    assert_eq!(all.len(), 1);
    let o = &all[0];
    assert_eq!((o.code.as_str(), o.doubts.len()), ("PLQP0100JC-A", 0), "{:?}", o.doubts);
    assert_eq!(o.answer("width"), "0.2500..0.3200..0.4000");
    assert_eq!(o.answer("height"), "1.6000");
    // Pin 1 is on a longer side.
    assert_eq!(o.answer("pins"), "30 x 20");
}

/// A gate with its table of functions on the next page.
fn gate(names: &[&str], heads: [&str; 3]) -> Vec<Page> {
    let mut first = page();
    write(&mut first, 60.0, 40.0, 14.0, "XY74HC999");
    drawing(&mut first, "(Top view)", names);
    let mut next = page();
    write(&mut next, 60.0, 100.0, 11.0, "Function Table");
    write(&mut next, 113.0, 114.0, 8.0, "Inputs");
    write(&mut next, 197.0, 114.0, 8.0, "Outputs");
    for (x, head) in [100.0, 150.0, 210.0].into_iter().zip(heads) {
        write(&mut next, x, 126.0, 8.0, head);
    }
    for (r, row) in [["H", "X", "Z"], ["L", "L", "L"], ["L", "H", "H"]].iter().enumerate() {
        for (x, level) in [100.0, 150.0, 210.0].into_iter().zip(row) {
            write(&mut next, x, 140.0 + 12.0 * r as f64, 8.0, level);
        }
    }
    vec![first, next]
}

#[test]
fn a_table_of_functions_is_a_second_look_at_logic() {
    let names = ["1~{G}", "1A", "1Y", "GND", "2A", "2Y", "2~{G}", "VCC"];
    let part = &read(&gate(&names, ["~{G}", "A", "Y"]))[0];
    assert!(part.pins.iter().all(|p| p.1 == Sure::Named), "{:?}", part.pins);
    let kinds: Vec<Kind> = part.pins.iter().map(|p| p.0.kind).collect();
    assert_eq!(kinds[..4], [Kind::Input, Kind::Input, Kind::TriState, Kind::PowerIn]);
    // Another index is another pin.
    let names = ["1~{G}", "C0", "1Y", "GND", "2A", "2Y", "2~{G}", "VCC"];
    let part = &read(&gate(&names, ["~{G}", "C4", "Y"]))[0];
    assert_eq!(part.pins[1].1, Sure::OnlyDrawing);
}

#[test]
fn two_pins_with_one_name_are_told() {
    let names = ["1A", "1Y", "1Y", "GND", "2A", "2G", "3G", "VCC"];
    let made = ready(&gate(&names, ["G", "A", "Y"]), Density::default());
    let open = &made[0].open;
    assert!(open.iter().any(|o| o == "pins 2 and 3 have the same name 1Y"), "{open:?}");
}

#[test]
fn the_page_that_identifies_pins() {
    let mut p = page();
    write(&mut p, 60.0, 80.0, 11.0, "1.4 Pin Identification");
    write(&mut p, 60.0, 100.0, 9.0, "ANI0 to ANI2,");
    write(&mut p, 60.0, 112.0, 9.0, "ANI16: Analog input");
    write(&mut p, 60.0, 124.0, 9.0, "P00 to P03: Port 0");
    write(&mut p, 60.0, 136.0, 9.0, "REGC: Regulator capacitance");
    write(&mut p, 320.0, 100.0, 9.0, "RESET: Reset");
    write(&mut p, 320.0, 112.0, 9.0, "VSS: Ground");
    let told = crate::pins::identified(&[p]);
    let find = |n: &str| told.iter().find(|t| t.names.iter().any(|m| m == n));
    for name in ["ANI0", "ANI1", "ANI16", "P00", "P03", "REGC", "RESET", "VSS"] {
        assert!(find(name).is_some(), "{name} in {told:?}");
    }
    assert_eq!(find("ANI1").map(|t| t.about.as_str()), Some("Analog input"));
    assert_eq!(find("P02").map(|t| t.kind.as_str()), Some("I/O"));
}

#[test]
fn old_codes_of_packages() {
    let new = crate::book::find("PRSP0016DH-B").map(|o| o.sizes);
    assert!(new.is_some());
    assert_eq!(crate::book::find("FP-16DAV").map(|o| o.sizes), new);
    assert_eq!(crate::book::find("FP-16DA").map(|o| o.sizes), new);
}

/// A table of sizes in sheets of memory chips: letter and first value in one cell, three values in
/// one wide cell, and a value with its old one still there.
#[test]
fn sizes_in_joined_cells() {
    let table = |rows: &[&str]| {
        let line = |t: &str| vec![crate::table::Line { text: t.trim().to_owned(), base: 0.0 }];
        crate::table::Table {
            page: 1,
            area: kurbo::Rect::ZERO,
            rows: rows.iter().map(|r| r.split('|').map(line).collect()).collect(),
            columns: vec![0.0; rows[0].split('|').count() + 1],
        }
    };
    let read = |rows: &[&str]| {
        let all = crate::outline::letters(&table(rows)).unwrap();
        all.into_iter().map(|(n, s)| (n, [s.min, s.nominal, s.max])).collect::<Vec<_>>()
    };
    let sizes = read(&[
        "SYMBOL MIN | NOM | MAX | NOTE",
        "A 0.45 | 0.55 | 0.60 |",
        "b 0.35 | 0.40 | 0.48 | 4",
        "D 4.90 | 5.00 | 5.10 |",
        "E 7.70 | | 8.108.26 |",
        "e 1.27 BSC | e 1.27 BSC | e 1.27 BSC |",
    ]);
    let of = |n: &str| sizes.iter().find(|s| s.0 == n).map(|s| s.1);
    assert_eq!(of("A"), Some([0.45, 0.55, 0.6]));
    assert_eq!(of("e"), Some([1.27; 3]));
    assert_eq!(of("E"), None);
    let sizes = read(&[
        "SYMBOL | MIN | NOM | MAX",
        "A | 0.80 | - | 1.00",
        "b | 0.35 | 0.40 | 0.48",
        "D | 5.90 6.00 6.10 | 5.90 6.00 6.10 | 5.90 6.00 6.10",
        "E | 7.90 | 8.00 | 8.10",
    ]);
    assert_eq!(sizes[1], ("D".to_owned(), [5.9, 6.0, 6.1]));
}

/// The metal of a transistor is the same as its middle lead, which is cut short.
#[test]
fn a_transistor_gets_its_package() {
    let mut p = page();
    write(&mut p, 60.0, 60.0, 14.0, "NP60N03");
    write(&mut p, 60.0, 90.0, 12.0, "N-CHANNEL POWER MOS FET");
    write(&mut p, 60.0, 300.0, 9.0, "TO-252 (MP-3ZK)");
    let sizes = ["6.5±0.2", "6.1±0.2", "2.3", "0.76±0.12", "1.0", "4.0", "5.1", "9.8"];
    for (i, size) in sizes.iter().enumerate() {
        write(&mut p, 60.0 + 60.0 * i as f64, 340.0, 9.0, size);
    }
    for (i, line) in ["1. Gate", "2. Drain", "3. Source", "4. Fin (Drain)"].iter().enumerate() {
        write(&mut p, 300.0, 400.0 + 12.0 * i as f64, 9.0, line);
    }
    let made = ready(&[p], Density::default());
    assert_eq!(made.len(), 1, "{made:?}");
    let part = &made[0];
    assert_eq!(part.inside, Some(ecad_package::Inside::Mosfet { is_p: false }));
    let pins: Vec<String> = part.pins.iter().map(|p| format!("{} {}", p.number, p.name)).collect();
    assert_eq!(pins, ["1 G", "2 D", "3 S"]);
    let foot = part.footprint.as_ref().unwrap();
    assert_eq!(foot.name, "TO-252-2_6.1x6.5mm_P2.3mm");
    assert_eq!(foot.pads.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["1", "3", "2"]);
    // What the drawing lacks is said, and nothing else is open.
    assert_eq!(part.open.len(), 1, "{:?}", part.open);
    assert!(part.open[0].contains("the length of the leads"));
}

/// A sheet of a maker that names the package at the end of each order number.
fn small_sheet(names: [&str; 5]) -> Vec<Page> {
    let mut first = page();
    write(&mut first, 60.0, 60.0, 16.0, "TPV6823");
    write(&mut first, 60.0, 780.0, 8.0, "www.3peak.com");
    let mut pins = page();
    write(&mut pins, 278.0, 161.0, 9.0, "TPV6823");
    write(&mut pins, 260.0, 174.0, 9.0, "SOT23-5 Package");
    write(&mut pins, 279.0, 188.0, 9.0, "Top View");
    let at = [(222.0, 1), (255.0, 2), (288.0, 3), (288.0, 4), (222.0, 5)];
    for ((y, n), name) in at.into_iter().zip(names) {
        let is_left = n < 4;
        write(&mut pins, if is_left { 277.0 } else { 318.0 }, y, 8.5, &n.to_string());
        write(&mut pins, if is_left { 220.0 } else { 358.0 }, y, 8.5, name);
    }
    // Text for the name of the part that nobody filled in.
    write(&mut pins, 283.0, 240.0, 6.0, "Part Number");
    let rows: [&[&str]; 6] = [
        &["PIN", "NAME", "I/O", "DESCRIPTION"],
        &["1", "OUT", "O", "Output"],
        &["2", "GND", "-", "Ground"],
        &["3", "IN", "I", "Input"],
        &["4", "EN", "O", "Enable input"],
        &["5", "VCC", "O", "Supply"],
    ];
    table(&mut pins, 60.0, 400.0, &[60.0, 80.0, 60.0, 250.0], &rows);
    let mut orders = page();
    let rows: [&[&str]; 3] = [
        &["Order Number", "Package", "Transport"],
        &["TPV6823-S5TR", "SOT23-5", "Tape and Reel, 3000"],
        &["TPV6823-S5TR-S", "SOT23-5", "Tape and Reel, 3000"],
    ];
    table(&mut orders, 60.0, 200.0, &[120.0, 80.0, 200.0], &rows);
    vec![first, pins, orders]
}

#[test]
fn the_end_of_an_order_number_gives_the_package() {
    let sheet = small_sheet(["OUT", "GND", "IN", "EN", "VCC"]);
    let orders = crate::ends::orders(&sheet);
    let all: Vec<_> =
        orders.iter().map(|o| (o.order.as_str(), o.product.as_str(), o.code)).collect();
    assert_eq!(
        all,
        [("TPV6823-S5TR", "TPV6823", Some("S5T")), ("TPV6823-S5TR-S", "TPV6823", Some("S5T"))]
    );
    let all = ready(&sheet, Density::default());
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].open.is_empty(), "{:?}", all[0].open);
    assert_eq!(all[0].orders, ["TPV6823-S5TR", "TPV6823-S5TR-S"]);
    assert!(all[0].footprint.as_ref().is_some_and(|f| f.name.starts_with("SOT-23-5")));
    // The sheet has `O` for the supply and for an input.
    let kind = |n: &str| all[0].pins.iter().find(|p| p.name == n).map(|p| p.kind);
    assert_eq!(kind("VCC"), Some(Kind::PowerIn));
    assert_eq!(kind("EN"), Some(Kind::Input));
}

#[test]
fn names_can_be_written_in_two_ways() {
    let open = |names| ready(&small_sheet(names), Density::default())[0].open.clone();
    assert!(open(["VOUT", "GND", "IN", "EN/NC", "VCC"]).is_empty());
    assert!(!open(["OUT", "GND", "EN", "IN", "VCC"]).is_empty());
}

#[test]
fn other_makers_have_no_such_order_numbers() {
    let mut sheet = small_sheet(["OUT", "GND", "IN", "EN", "VCC"]);
    sheet[0].words.retain(|w| !w.text.contains("3peak"));
    assert!(crate::ends::orders(&sheet).is_empty());
}

#[test]
fn three_pins_are_read_only_in_a_drawing_of_a_package() {
    let draw = |title: &str| {
        let mut p = page();
        write(&mut p, 270.0, 150.0, 9.0, title);
        for (y, n, name) in [(200.0, "1", "GND"), (240.0, "2", "RESET")] {
            write(&mut p, 270.0, y, 8.0, n);
            write(&mut p, 235.0, y, 8.0, name);
        }
        write(&mut p, 320.0, 220.0, 8.0, "3");
        write(&mut p, 340.0, 220.0, 8.0, "VDD");
        crate::pinout::read(&p, 1)
    };
    let all = draw("SOT23-3 Top View");
    assert_eq!(all.len(), 1);
    let names: Vec<&str> = all[0].pins.iter().map(|p| p.1.as_str()).collect();
    assert_eq!(names, ["GND", "RESET", "VDD"]);
    assert!(draw("Table 3").is_empty());
}
