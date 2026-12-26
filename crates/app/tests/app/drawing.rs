//! Making new things on a schematic.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::{Button, Event, Key};
use ecad_scene::{Ink, Surface};

const G: f64 = 1.27;

impl Person {
    /// Presses a letter as a keyboard does, which also types it.
    fn letter(&mut self, c: char) {
        self.presses(Key::Letter(c));
        self.types(&c.to_string());
    }

    /// The wires of the page that is shown, in steps of the grid.
    fn wire_ends(&self) -> Vec<[f64; 4]> {
        let page = self.doc().pages.as_ref().unwrap().page();
        let g = |v: i32| (v as f64 / 1.27e6 * 100.0).round() / 100.0;
        let ends = |l: &ecad_schematic::Line| [g(l.from.x), g(l.from.y), g(l.to.x), g(l.to.y)];
        page.lines.iter().map(ends).collect()
    }

    fn labels(&self) -> Vec<(String, f64, f64)> {
        let page = self.doc().pages.as_ref().unwrap().page();
        let mm = |v: i32| v as f64 / 1e6;
        page.labels.iter().map(|l| (l.text.clone(), mm(l.at.x), mm(l.at.y))).collect()
    }

    fn told_last(&self) -> &str {
        self.app.notice.as_ref().map_or("", |n| &n.text)
    }
}

/// R3 on the lower sheet, with nothing on its pin 2 at 55.88, 101.6.
fn below(name: &str) -> Person {
    let (mut p, _) = Person::with_schematic(name);
    p.app.run(Command::NextSheet);
    p.wait(1.0);
    p.clicks(50.8, 101.6);
    p
}

#[test]
fn a_wire_starts_at_a_pin_and_ends_with_a_double_click() {
    let mut p = below("wire");
    let before = p.wire_ends().len();
    p.points(55.6, 101.4);
    p.letter('w');
    p.points(70.0, 90.1);
    p.wait(0.2);
    // It is shown on a copy only.
    assert!(p.app.on_trial().is_some());
    assert_eq!(p.wire_ends().len(), before);
    p.clicks(70.0, 90.1);
    p.clicks(70.0, 90.1);
    assert!(p.app.on_trial().is_none());
    // Out of the pin first, then up.
    let (x, y) = (55.88 / G, 101.6 / G);
    assert_eq!(p.wire_ends()[before..], [[x, y, 55.0, y], [55.0, y, 55.0, 71.0]]);
    p.command('z');
    assert_eq!(p.wire_ends().len(), before);
}

#[test]
fn a_wire_ends_where_it_can_be_joined() {
    let (mut p, _) = Person::with_schematic("join");
    // From the left pin of R1 to the wire between R2 and the sheet.
    p.points(45.72, 50.8);
    p.letter('w');
    p.points(90.0, 60.0);
    p.clicks(90.17, 70.0);
    p.clicks(90.17, 51.2);
    assert!(!p.app.move_warning().is_some_and(|w| w.contains("Net-(")));
    let wires = p.wire_ends();
    for new in [[36.0, 40.0, 36.0, 55.0], [36.0, 55.0, 71.0, 55.0], [71.0, 55.0, 71.0, 40.0]] {
        assert!(wires.contains(&new), "{wires:?}");
    }
    // The tool stays for the next one, and Escape puts it away.
    p.points(45.72, 50.8);
    p.presses(Key::Escape);
    p.clicks(50.8, 50.8);
    assert_eq!(p.has(), ["Part  R1"]);
    let page = p.doc().pages.as_ref().unwrap().page();
    assert_eq!(page.junctions.len(), 1);
}

#[test]
fn a_wire_joins_only_what_it_ends_at() {
    let mut p = below("past");
    // A short wire in the simple way from pin 2 of R3 to a place on the right and below.
    p.points(63.5, 101.6);
    p.letter('w');
    p.clicks(63.5, 101.6);
    p.clicks(68.58, 101.6);
    p.clicks(68.58, 101.6);
    let before = p.wire_ends();
    p.clicks(55.88, 101.6);
    p.clicks(76.2, 106.68);
    p.clicks(76.2, 106.68);
    let lines = p.wire_ends();
    let new = &lines[before.len()..];
    let (y, from, to) = (80.0, 50.0, 54.0);
    assert_eq!(new.first().map(|l| (l[0], l[1])), Some((44.0, y)), "{lines:?}");
    assert!(new.iter().any(|l| (l[2], l[3]) == (60.0, 84.0)), "{new:?}");
    // Along the short wire or over one of its ends.
    let meets = |l: &&[f64; 4]| {
        let (left, right) = (l[0].min(l[2]), l[0].max(l[2]));
        let (top, bottom) = (l[1].min(l[3]), l[1].max(l[3]));
        let ends = [from, to].iter().any(|x| left <= *x && *x <= right);
        top <= y && y <= bottom && ends
    };
    assert_eq!(new.iter().find(meets), None, "{new:?}");
}

#[test]
fn a_wire_is_pulled_out_of_a_pin() {
    let mut p = below("pull");
    p.app.run(Command::ZoomToSelection);
    p.wait(2.0);
    let before = p.wire_ends().len();
    p.points(55.88, 101.6);
    p.does(Event::Press(Button::Left));
    p.points(60.0, 101.6);
    p.points(80.0, 101.6);
    p.does(Event::Release(Button::Left));
    // Nothing is there, so it goes on.
    p.points(80.0, 120.0);
    p.wait(0.2);
    p.presses(Key::Backspace);
    p.points(66.04, 101.6);
    p.presses(Key::Enter);
    let (x, y) = (55.88 / G, 101.6 / G);
    assert_eq!(p.wire_ends()[before..], [[x, y, 52.0, y]]);
    // The tool was only there for this wire.
    p.clicks(50.8, 101.6);
    assert_eq!(p.has(), ["Part  R3"]);
}

#[test]
fn labels_are_named_where_they_go_and_count_on() {
    let mut p = below("label");
    p.letter('l');
    p.clicks(55.88, 101.6);
    p.types("D0");
    p.wait(0.2);
    p.presses(Key::Enter);
    p.clicks(100.33, 50.8);
    p.presses(Key::Enter);
    p.clicks(100.33, 60.96);
    p.presses(Key::Escape);
    p.presses(Key::Escape);
    let labels: Vec<String> = p.labels().into_iter().map(|l| l.0).collect();
    assert_eq!(labels, ["OUT", "D0", "D1"]);
    p.clicks(55.88, 101.6);
    assert_eq!(p.has(), ["Pin  R3 2  /Power/D0"]);
}

#[test]
fn a_label_that_joins_two_names_says_so() {
    let (mut p, _) = Person::with_schematic("joins");
    p.letter('l');
    p.clicks(90.17, 50.8);
    p.types("IN");
    p.wait(0.2);
    assert_eq!(p.app.move_warning().unwrap(), "Joins /IN and /Power/OUT");
    p.presses(Key::Tab);
    p.presses(Key::Enter);
    assert_eq!(p.labels().last().unwrap(), &("IN".to_owned(), 90.17, 50.8));
    assert!(p.told_last().starts_with("Joined"), "{}", p.told_last());
}

#[test]
fn an_offer_is_taken_with_the_arrows() {
    let (mut p, _) = Person::with_schematic("offer");
    p.letter('l');
    p.clicks(120.65, 120.65);
    p.types("i");
    p.presses(Key::Down);
    p.presses(Key::Enter);
    assert_eq!(p.labels().last().unwrap().0, "IN");
}

#[test]
fn pins_are_marked_as_unused_and_back() {
    let mut p = below("unused");
    let marks = |p: &Person| p.doc().pages.as_ref().unwrap().page().no_connects.len();
    p.letter('x');
    p.clicks(55.6, 101.6);
    assert_eq!(marks(&p), 1);
    p.wait(1.0);
    p.clicks(55.6, 101.6);
    assert_eq!(marks(&p), 0);
    p.clicks(120.0, 120.0);
    assert!(p.told_last().contains("end of a pin"));
}

#[test]
fn texts_have_several_lines() {
    let (mut p, dir) = Person::with_schematic("text");
    p.letter('t');
    p.clicks(120.65, 120.65);
    p.types("One \"two\"");
    p.does(Event::Mods(ecad_app::input::Mods { shift: true, ..Default::default() }));
    p.presses(Key::Enter);
    p.does(Event::Mods(Default::default()));
    p.types("three");
    // A click elsewhere puts it down and starts another, which stays empty.
    p.clicks(200.0, 180.0);
    p.command('s');
    let text = std::fs::read_to_string(dir.join("test.kicad_sch")).unwrap();
    assert!(text.contains(r#"(text "One \"two\"\nthree""#), "{text}");
}

#[test]
fn a_wire_leaves_a_bus_through_an_entry() {
    let mut p = below("bus");
    p.letter('b');
    p.clicks(80.01, 60.96);
    p.clicks(80.01, 120.65);
    p.clicks(80.01, 120.65);
    p.points(55.88, 101.6);
    p.letter('w');
    p.clicks(80.01, 104.14);
    let page = p.doc().pages.as_ref().unwrap().page();
    assert_eq!((page.bus_entries.len(), page.lines.iter().filter(|l| l.is_bus).count()), (1, 1));
    let e = &page.bus_entries[0];
    let end = page.lines.iter().any(|l| !l.is_bus && (l.to == e.to || l.from == e.to));
    assert!(end, "{:?} {:?}", page.bus_entries, page.lines);
}

#[test]
fn the_first_wire_of_a_page_is_seen_while_it_is_drawn() {
    let page = "(kicad_sch (version 20250114) (generator \"test\") (paper \"A4\") (lib_symbols))";
    let folder = std::env::temp_dir().join(format!("ecad-first-wire-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("first.kicad_sch");
    std::fs::write(&path, page).unwrap();
    let mut p = Person::at(Document::open(&path).unwrap());
    std::fs::remove_dir_all(&folder).unwrap();
    let shows_wires = |p: &Person| {
        let is_wire = |s: Surface| matches!(s, Surface::Ink(Ink::Wire, _));
        p.app.paints().iter().any(|p| is_wire(p.surface))
    };
    assert!(!shows_wires(&p));
    p.points(140.0, 100.0);
    p.letter('w');
    p.clicks(140.0, 100.0);
    p.points(160.0, 110.0);
    p.wait(0.2);
    assert!(shows_wires(&p));
}
