//! Parts made from a pin table and dimensions.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::input::{Event, Key, Mods};
use std::time::Duration;

const TABLE: &str = "Pin\tName\tType\n1\tVIN\tP\n2\tGND\tP\n3\tFLUX\t\n4\tOUT\tO\nEP\tGND\tP\n";

impl Person {
    fn makes(&mut self) {
        self.does(Event::Mods(Mods { command: true, ..Mods::default() }));
        self.presses(Key::Enter);
        self.does(Event::Mods(Mods::default()));
        while self.app.is_adding_parts() {
            std::thread::sleep(Duration::from_millis(2));
            self.wait(0.01);
        }
    }

    fn fills_in(&mut self, answers: &[&str]) {
        for a in answers {
            self.presses(Key::Tab);
            if !a.is_empty() {
                self.types(a);
            }
        }
    }
}

#[test]
fn a_part_is_made_from_a_datasheet() {
    let (mut p, dir) = Person::with_schematic("make-part");
    p.app.own_parts = Some(dir.join("own"));
    p.app.run(Command::MakePart);
    p.wait(0.05);
    assert!(p.app.new_part().unwrap().is_err());
    // Wherever the caret is, a table goes to its place, and the name is asked next.
    p.does(Event::Paste(TABLE.to_owned()));
    assert_eq!(p.app.new_part().unwrap().unwrap_err(), "Give the part a name");
    p.types("ZQX4711");
    let hints = p.app.new_part().unwrap().unwrap();
    assert!(hints.len() == 1 && hints[0].starts_with("The kind of 1 pin"), "{hints:?}");

    // Letter, description, link, package, and its dimensions.
    p.fills_in(&["", "Flux gate", "", "WSON"]);
    assert!(p.app.new_part().unwrap().unwrap_err().starts_with("Still needed: Body"));
    p.fills_in(&["7"]);
    assert!(p.app.new_part().unwrap().unwrap_err().starts_with("One side has fewer pins"));
    p.presses(Key::Backspace);
    p.types("4");
    p.fills_in(&["2 x 2", "0.3", "0.25", "0.65"]);
    let hints = p.app.new_part().unwrap().unwrap();
    assert!(hints.contains(&"Pins without a pad: EP".to_owned()), "{hints:?}");
    p.fills_in(&["1 x 1.2"]);
    assert_eq!(p.app.new_part().unwrap().unwrap().len(), 1);

    p.points(100.0, 100.0);
    p.makes();
    assert_eq!(p.app.notice.as_ref().unwrap().text, "ZQX4711 is in your library");
    assert!(p.app.new_part().is_none());
    p.clicks(101.6, 101.6);
    let design = &p.doc().pages.as_ref().unwrap().design;
    assert!(design.parts.iter().any(|p| p.value == "ZQX4711"));
    let page = design.pages[0].1.doc.write(Default::default());
    assert!(page.contains("\"My_Parts:WSON-4-1EP_2x2mm"), "it knows its footprint");
    p.presses(Key::Escape);

    // The next one starts empty.
    p.app.run(Command::MakePart);
    p.wait(0.05);
    assert!(p.app.new_part().unwrap().unwrap_err().starts_with("Paste the pin table"));
}

#[test]
fn what_was_typed_is_still_there_after_escape() {
    let (mut p, dir) = Person::with_schematic("make-later");
    p.app.own_parts = Some(dir.join("own"));
    p.app.run(Command::MakePart);
    p.does(Event::Paste(TABLE.to_owned()));
    p.types("Later");
    p.presses(Key::Escape);
    p.wait(0.05);
    assert!(p.app.new_part().is_none());
    p.app.run(Command::MakePart);
    p.wait(0.05);
    assert!(p.app.new_part().unwrap().is_ok());
}

#[test]
fn sides_can_have_different_numbers_of_pins() {
    let (mut p, dir) = Person::with_schematic("make-uneven");
    p.app.own_parts = Some(dir.join("own"));
    p.app.run(Command::MakePart);
    p.wait(0.05);
    let table = "Pin\tName\tType\n1\tVIN\tP\n2\tGND\tP\n3\tEN\tI\n4\tFB\tI\n5\tOUT\tP\n";
    p.does(Event::Paste(table.to_owned()));
    p.types("ZQX5");
    p.fills_in(&["", "", "", "SOT-23", "5", "1.6 x 2.9", "2.8", "0.3..0.6", "0.3..0.5", "0.95"]);
    assert_eq!(p.app.new_part().unwrap(), Ok(vec![]));
}
