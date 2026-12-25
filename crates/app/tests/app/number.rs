//! Numbers of parts.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::input::{Event, Key, Mods};

impl Person {
    fn references(&self) -> Vec<String> {
        let design = &self.doc().pages.as_ref().unwrap().design;
        let mut all: Vec<_> = design.parts.iter().map(|p| p.reference.clone()).collect();
        all.sort();
        all
    }

    fn asks_for_numbers(&mut self) {
        self.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
        self.presses(Key::Letter('n'));
        self.does(Event::Mods(Mods::default()));
    }
}

#[test]
fn numbers_close_up_on_all_sheets() {
    let (mut p, dir) = Person::with_schematic("numbers");
    // All of them are in order.
    p.asks_for_numbers();
    assert_eq!(p.app.new_numbers(), []);
    p.presses(Key::Escape);
    p.clicks(50.8, 50.8);
    p.presses(Key::Delete);
    assert_eq!(p.references(), ["R2", "R3"]);

    p.asks_for_numbers();
    assert_eq!(p.app.new_numbers(), [("R2", "R1"), ("R3", "R2")]);
    p.presses(Key::Escape);
    assert_eq!((p.references(), p.app.new_numbers().len()), (vec!["R2".into(), "R3".into()], 0));
    p.asks_for_numbers();
    p.presses(Key::Enter);
    assert_eq!(p.references(), ["R1", "R2"]);

    // The page that is not shown is saved as well.
    p.app.run(Command::Save);
    let sub = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path());
    let texts = sub.filter_map(|f| std::fs::read_to_string(f).ok());
    let texts: Vec<String> = texts.filter(|t| t.contains("(kicad_sch")).collect();
    assert_eq!((texts.len(), texts.iter().any(|t| t.contains("\"R3\""))), (2, false));
    // One step takes it back everywhere.
    p.command('z');
    assert_eq!(p.references(), ["R2", "R3"]);
}

#[test]
fn a_copy_counts_on_from_its_original() {
    let (mut p, _) = Person::with_schematic("copies");
    // R1 is free again, but a copy of R2 comes after it.
    p.clicks(50.8, 50.8);
    p.presses(Key::Delete);
    p.wait(1.0);
    p.clicks(76.2, 50.8);
    p.command('d');
    p.clicks(76.2, 81.28);
    assert_eq!(p.references(), ["R2", "R3", "R4"]);
}
