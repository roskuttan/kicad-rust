//! What is said about the thing under the pointer.

use crate::person::Person;
use ecad_app::document::{Document, Target};
use ecad_app::facts::Unit;
use ecad_app::input::Key;
use ecad_board::Board;
use ecad_geom::pt;

/// A supply, a chip with its capacitor and crystal, and an LED at a pin.
fn board() -> Document {
    let part = |lib: &str,
                name: &str,
                value: &str,
                x: i32,
                pads: &[(&str, i32, &str, &str, &str)]| {
        let pads: String = pads
            .iter()
            .map(|(number, x, net, function, kind)| {
                format!(
                    r#"(pad "{number}" smd rect (at {x} 0) (size 0.6 0.6) (layers "F.Cu") (net "{net}")
                    (pinfunction "{function}") (pintype "{kind}"))"#
                )
            })
            .collect();
        format!(
            r#"(footprint "{lib}" (layer "F.Cu") (at {x} 10)
            (property "Reference" "{name}" (at 0 3) (layer "F.SilkS"))
            (property "Value" "{value}" (at 0 4) (layer "F.Fab")) {pads})"#
        )
    };
    let two = |lib: &str, name: &str, value: &str, x: i32, a: &str, b: &str| {
        part(lib, name, value, x, &[("1", -1, a, "", "passive"), ("2", 1, b, "", "passive")])
    };
    let parts = [
        part(
            "Package_TO_SOT_SMD:SOT-23",
            "U1",
            "LDO",
            10,
            &[
                ("1", -1, "+5V", "VIN", "power_in"),
                ("2", 0, "GND", "GND", "power_in"),
                ("3", 1, "+3V3", "VOUT", "power_out"),
            ],
        ),
        part(
            "Package_QFP:LQFP",
            "U2",
            "MCU",
            20,
            &[
                ("1", -2, "+3V3", "VDD", "power_in"),
                ("2", -1, "GND", "VSS", "power_in"),
                ("3", 0, "/LED", "PA1", "output"),
                ("4", 1, "/RESET", "NRST", "input"),
                ("5", 2, "unconnected-(U2-Pad5)", "PA2", "bidirectional"),
            ],
        ),
        two("Capacitor_SMD:C_0402", "C1", "100n", 30, "+3V3", "GND"),
        two("Resistor_SMD:R_0402", "R1", "330", 35, "/LED", "/LED_A"),
        two("LED_SMD:LED_0603", "D1", "red", 40, "/LED_A", "GND"),
        two("Resistor_SMD:R_0402", "R2", "10k", 45, "+3V3", "/RESET"),
        two("Resistor_SMD:R_0402", "R3", "330", 50, "+5V", "/ON"),
        two("LED_SMD:LED_0603", "D2", "red", 55, "/ON", "GND"),
        r#"(segment (start 30 20) (end 40 20) (width 0.25) (layer "F.Cu") (net "/LED"))"#.into(),
        r#"(via (at 50 20) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (net "GND"))"#.into(),
    ];
    let layers =
        r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user))"#;
    let text =
        format!(r#"(kicad_pcb (version 20260206) (generator "x") {layers} {})"#, parts.concat());
    Document::new("test.kicad_pcb".into(), Board::parse(text).unwrap())
}

fn said(doc: &Document, target: Target) -> String {
    let e = doc.explain(target, Unit::Millimetre).unwrap();
    format!("{} | {} | {}", e.title, e.says.join(" "), e.lesson.unwrap_or("-"))
}

#[test]
fn parts_are_told_by_what_they_do_here() {
    let doc = board();
    let told: Vec<String> = (0..8).map(|i| said(&doc, Target::Part(i))).collect();
    let ends = [
        "Here it makes +3V3 from +5V. | power",
        "Here it runs from +3V3 and is joined to R1 and R2. | placement",
        "Here it steadies the supply right at pin 1 of U2. It belongs close to it. | decoupling",
        "Here it limits the current of D1. | led",
        "Here R1 limits its current. | led",
        "Here it holds RESET at +3V3 while nothing else drives it. | value",
        "Here it limits the current of D2 to about 9.1 mA. | led",
        "Here R3 limits its current. | led",
    ];
    for (told, end) in told.iter().zip(ends) {
        assert!(told.ends_with(end), "{told}");
    }
    assert!(told[3].starts_with("R1, resistor 330 | Lets through only so much current."));
}

#[test]
fn asking_twice_opens_the_lesson() {
    let mut p = Person::at(board());
    let title = |p: &Person| p.app.asked().map(|e| e.title.clone());
    // Between the pads of R1.
    p.points(36.0, 10.0);
    p.presses(Key::Letter('?'));
    assert_eq!(title(&p).as_deref(), Some("Pin 2 of R1"));
    p.presses(Key::Escape);
    assert_eq!(title(&p), None);
    p.points(35.0, 20.0);
    p.presses(Key::Letter('?'));
    let e = p.app.asked().unwrap();
    assert_eq!(e.title, "Track, 0.25 mm wide");
    assert_eq!(e.says[1], "LED joins pin 3 of U2 and R1.");
    p.presses(Key::Letter('?'));
    assert_eq!(title(&p), None);
    assert_eq!(p.app.guide.lesson().map(|l| l.id), Some("tracks"));
    // A click elsewhere goes on with the work.
    p.presses(Key::Escape);
    p.presses(Key::Letter('?'));
    assert!(title(&p).is_some());
    p.clicks(12.0, 20.0);
    assert_eq!(title(&p), None);
}

#[test]
fn pages_are_explained_without_a_board() {
    let (p, _) = Person::with_schematic("asked");
    let pages = p.doc().pages.as_ref().unwrap();
    let all = pages.page();
    let count = (all.sheets.len() + all.symbols.len() + all.labels.len()) as u32;
    assert!(count > 0);
    for i in 0..count {
        let told = said(p.doc(), Target::Part(i));
        assert!(!told.starts_with(" |"), "{told}");
    }
}

/// Asks about what is at a place, and waits for the reasons.
fn asks(p: &mut Person, x: f64, y: f64) {
    p.points(x, y);
    p.presses(Key::Letter('?'));
    while p.app.is_reasoning() {
        std::thread::sleep(std::time::Duration::from_millis(1));
        p.wait(0.01);
    }
    p.wait(0.01);
}

/// Two pins with a way between them, and a track that ends in the open.
fn with_detour() -> Document {
    let pad = |name: &str, x: i32| {
        format!(
            r#"(footprint "TestPoint:Pad" (layer "F.Cu") (at {x} 20)
            (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "/SIG")))"#
        )
    };
    let track = |net: &str, a: (i32, i32), b: (i32, i32)| {
        format!(
            r#"(segment (start {} {}) (end {} {}) (width 0.25) (layer "F.Cu") (net "{net}"))"#,
            a.0, a.1, b.0, b.1
        )
    };
    let items = [
        pad("TP1", 10),
        pad("TP2", 30),
        track("/SIG", (10, 20), (10, 10)),
        track("/SIG", (10, 10), (30, 10)),
        track("/SIG", (30, 10), (30, 20)),
        track("/LOOSE", (40, 10), (40, 20)),
    ];
    let layers = r#"(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))"#;
    let text =
        format!(r#"(kicad_pcb (version 20260206) (generator "x") {layers} {})"#, items.concat());
    Document::new("test.kicad_pcb".into(), Board::parse(text).unwrap())
}

#[test]
fn a_track_says_why_and_can_be_put_right() {
    let mut p = Person::at(with_detour());
    asks(&mut p, 20.0, 10.0);
    let says: Vec<&str> = p.app.why().iter().map(|b| b.says.as_str()).collect();
    assert_eq!(says[0], "It joins TP1 with TP2.");
    assert!(says[1].ends_with("longer than the shortest way, which is free on F.Cu."), "{says:?}");
    p.app.settle_why(1);
    p.wait(0.1);
    assert!(p.app.asked().is_none());
    let count = |p: &Person| p.doc().board.tracks.len();
    assert_eq!(count(&p), 2);
    p.command('z');
    assert_eq!(count(&p), 4);
    // Once the board is another, what was said about it may be wrong.
    asks(&mut p, 20.0, 10.0);
    assert!(p.app.asked().is_some());
    p.command('y');
    p.wait(0.1);
    assert!(p.app.asked().is_none());
}

#[test]
fn an_empty_place_asks_about_the_whole_board() {
    let mut p = Person::at(with_detour());
    asks(&mut p, 20.0, 30.0);
    let judged = p.app.judgement().unwrap();
    assert_eq!((judged.fine, judged.flawed), (0, 4));
    assert_eq!(judged.flaws.len(), 2);
    let loose = judged.flaws.iter().find(|f| f.because.says.starts_with("It leads nowhere"));
    p.app.ask_about(loose.unwrap().node);
    p.wait(1.0);
    assert_eq!(p.app.asked().unwrap().title, "Track, 0.25 mm wide");
    assert_eq!(p.doc().selection.len(), 1);
}

#[test]
fn a_part_says_why_it_is_there_and_can_be_brought_nearer() {
    let mut own = Board::clone(&board().board);
    let edge = r#"(gr_rect (start 0 0) (end 70 30) (stroke (width 0.1) (type solid)) (fill no)
        (layer "Edge.Cuts"))"#;
    own.edit("", |e| e.add(edge)).unwrap();
    let far = own.footprints.iter().find(|f| f.reference() == "C1").unwrap().node;
    own.edit("", |e| e.translate(&[far], pt(0, 17_000_000))).unwrap();
    let mut p = Person::at(Document::new("test.kicad_pcb".into(), own));
    asks(&mut p, 30.0, 27.0);
    assert_eq!(p.app.asked().unwrap().title, "C1, capacitor 100n");
    let says = &p.app.why()[0].says;
    assert!(says.starts_with("Nothing on +3V3 is closer to pin 1 of U2 than this"), "{says}");
    let place = |p: &Person| {
        let all = &p.doc().board.footprints;
        all.iter().find(|f| f.reference() == "C1").unwrap().transform.translate
    };
    let before = place(&p);
    p.app.settle_why(0);
    p.wait(0.1);
    assert!(place(&p).y < before.y - 10_000_000);
    p.command('z');
    assert_eq!(place(&p), before);

    // The board as a whole names it too.
    asks(&mut p, 60.0, 25.0);
    let flaws = &p.app.judgement().unwrap().flaws;
    let own = flaws.iter().find(|f| f.part.is_some()).unwrap();
    p.app.ask_about(own.node);
    p.wait(1.0);
    assert_eq!(p.doc().selection.len(), 1);
    assert!(matches!(p.doc().selection[0], Target::Part(_)));
}
