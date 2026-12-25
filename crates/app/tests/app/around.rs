//! What a chip needs around it, and two chips that are joined.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::checks::{Decision, Kind};
use ecad_app::document::Document;
use ecad_app::input::{Event, Key, Mods};
use ecad_schematic::{Design, Page};

const F: &str = "(effects (font (size 1.27 1.27)))";
const CHIPS: [(&str, &str, f64, [(&str, &str); 6]); 2] = [
    (
        "CHIP9000",
        "U1",
        76.2,
        [
            ("power_in", "VDD"),
            ("input", "~{RESET}"),
            ("output", "TXD"),
            ("input", "RXD"),
            ("input", "GPIO7"),
            ("power_in", "GND"),
        ],
    ),
    (
        "CHIP7000",
        "U2",
        165.1,
        [
            ("power_in", "VCC"),
            ("output", "TX"),
            ("input", "RX"),
            ("input", "AUX"),
            ("input", "MORE"),
            ("power_in", "GND"),
        ],
    ),
];

/// Two chips that nothing is joined to.
fn chips(wires: &str) -> String {
    let (mut library, mut placed) = (String::new(), String::new());
    for (i, (name, reference, x, pins)) in CHIPS.iter().enumerate() {
        let right = i == 0;
        let pin = |(i, (kind, name)): (usize, &(&str, &str))| {
            let (x, angle) = if right { (12.7, 180) } else { (-12.7, 0) };
            let y = -5.08 * i as f64;
            format!(
                r#"(pin {kind} line (at {x} {y} {angle}) (length 2.54) (name "{name}" {F}) (number "{}" {F}))"#,
                i + 1
            )
        };
        let pins: String = pins.iter().enumerate().map(pin).collect();
        library += &format!(
            r#"(symbol "T:{name}" (in_bom yes) (on_board yes) (property "Reference" "U" (at 0 5 0) {F}) (property "Value" "{name}" (at 0 7 0) {F})
  (symbol "{name}_1_1" (rectangle (start -10.16 2.54) (end 10.16 -27.94) (stroke (width 0.254) (type default)) (fill (type background))) {pins}))"#
        );
        placed += &format!(
            r#"(symbol (lib_id "T:{name}") (at {x} 63.5 0) (unit 1) (in_bom yes) (on_board yes) (dnp no) (uuid "30000000-0000-0000-0000-00000000000{i}")
  (property "Reference" "{reference}" (at {x} 57.15 0) {F}) (property "Value" "{name}" (at {x} 93.98 0) {F})
  (instances (project "" (path "/10000000-0000-0000-0000-000000000000" (reference "{reference}") (unit 1)))))"#
        );
    }
    format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "10000000-0000-0000-0000-000000000000") (paper "A4") (lib_symbols {library}) {placed} {wires})"#
    )
}

fn person() -> Person {
    let design = Design::new("chips.kicad_sch".as_ref(), Page::parse(chips("")).unwrap());
    Person::at(Document::schematic("chips.kicad_sch".into(), design))
}

impl Person {
    fn waits_for_the_helper(&mut self) {
        self.wait(0.05);
        while self.app.is_looking_around() {
            std::thread::sleep(std::time::Duration::from_millis(2));
            self.wait(0.02);
        }
    }

    fn holds_shift(&mut self, shift: bool) {
        self.does(Event::Mods(Mods { shift, ..Mods::default() }));
    }

    fn joined(&self, a: (&str, &str), b: (&str, &str)) -> bool {
        self.doc().pages.as_ref().unwrap().nets.all.iter().any(|n| {
            let has = |p: (&str, &str)| n.nodes.iter().any(|n| (&*n.reference, &*n.pin) == p);
            has(a) && has(b)
        })
    }
}

#[test]
fn a_chip_says_what_it_needs_and_one_key_draws_it() {
    let mut p = person();
    let before = p.parts();
    assert!(p.app.offers_around().is_empty());
    p.clicks(76.2, 76.2);
    p.waits_for_the_helper();
    let offered = p.app.offers_around();
    assert!(offered.iter().any(|o| o == "100nF"), "{offered:?}");
    p.holds_shift(true);
    p.presses(Key::Letter('a'));
    p.holds_shift(false);
    p.waits_for_the_helper();
    let now = p.parts();
    assert!(now.len() > before.len(), "{now:?}");
    assert!(now.iter().any(|n| n.starts_with('C') && n.contains("100n")), "{now:?}");
    // The chip is still selected and does not ask for the same again.
    p.waits_for_the_helper();
    assert!(!p.app.offers_around().contains(&"100nF".to_owned()));
    p.command('z');
    assert_eq!(p.parts(), before);
}

#[test]
fn two_chips_are_joined_the_right_way_round() {
    let mut p = person();
    p.clicks(76.2, 76.2);
    p.holds_shift(true);
    p.clicks(165.1, 76.2);
    p.holds_shift(false);
    p.waits_for_the_helper();
    assert_eq!(p.app.offers_around(), ["UART"]);
    p.app.run(Command::Around);
    p.waits_for_the_helper();
    assert!(p.joined(("U1", "3"), ("U2", "3")) && p.joined(("U1", "4"), ("U2", "2")));
    p.command('z');
    assert!(!p.joined(("U1", "3"), ("U2", "3")));
}

#[test]
fn nothing_is_drawn_while_one_only_looks() {
    let mut p = person();
    let before = p.parts();
    p.command('l');
    p.clicks(76.2, 76.2);
    p.app.run(Command::Around);
    p.waits_for_the_helper();
    assert!(p.app.offers_around().is_empty());
    assert_eq!(p.parts(), before);
}

#[test]
fn swapped_lines_are_in_the_list_until_someone_says_they_are_fine() {
    let dir = std::env::temp_dir().join(format!("ecad-swapped-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("chips.kicad_sch");
    // TXD on TX.
    let wire = r#"(wire (pts (xy 88.9 73.66) (xy 120.65 73.66)) (stroke (width 0)) (uuid "w1"))
        (wire (pts (xy 120.65 73.66) (xy 120.65 68.58)) (stroke (width 0)) (uuid "w2"))
        (wire (pts (xy 120.65 68.58) (xy 152.4 68.58)) (stroke (width 0)) (uuid "w3"))"#;
    std::fs::write(&file, chips(wire)).unwrap();
    let mut p = Person::at(Document::open(&file).unwrap());
    let all = p.hears_of_mistakes();
    let is_slip = |f: &ecad_app::checks::Finding| matches!(f.kind, Kind::Join(_));
    let at = p.app.checks.found().unwrap().iter().position(is_slip).expect("it is found");
    p.app.decide(Decision::Leave(at));
    let less = p.hears_of_mistakes();
    assert_eq!(less.len(), all.len() - 1);
    let mut q = Person::at(Document::open(&file).unwrap());
    assert_eq!(q.hears_of_mistakes(), less);
    q.app.decide(Decision::Mind(0));
    assert_eq!(q.hears_of_mistakes(), all);
    q.app.decide(Decision::Hide(at));
    assert_eq!((q.hears_of_mistakes(), q.app.checks.left_out()), (less, [0, 1]));
    q.app.decide(Decision::Unhide(0));
    assert_eq!(q.hears_of_mistakes(), all);
    std::fs::remove_dir_all(dir).unwrap();
}
