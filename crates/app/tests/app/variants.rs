//! Variants of a design, on its schematic and its board.

use crate::person::Person;
use crate::project::board;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::facts::Unit;
use ecad_app::input::{Event, Key, Mods};
use std::path::PathBuf;

impl Person {
    fn with_halves(name: &str) -> (Person, PathBuf) {
        let (mut p, dir) = Person::with_schematic(name);
        let path = dir.join("test.kicad_pcb");
        std::fs::write(&path, board()).unwrap();
        p.app.meet(Document::open(&path).unwrap());
        (p, dir)
    }

    fn lists_variants(&mut self) -> Vec<String> {
        self.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
        self.presses(Key::Letter('v'));
        self.does(Event::Mods(Mods::default()));
        self.wait(0.05);
        self.app.offered_variants()
    }

    fn enters(&mut self, words: &str) {
        self.types(words);
        self.wait(0.05);
        self.presses(Key::Enter);
        self.wait(0.05);
    }

    fn sets_value(&mut self, new: &str) {
        self.presses(Key::Letter('v'));
        self.wait(0.05);
        self.command('a');
        self.enters(new);
    }

    /// The value of what is selected.
    fn value(&self) -> String {
        let doc = self.doc();
        let [t] = doc.selection[..] else { panic!("one part is selected") };
        doc.setting(t, &ecad_app::settings::Setting::Value, Unit::default())
    }
}

#[test]
fn a_variant_has_its_own_values_on_both_halves() {
    let (mut p, dir) = Person::with_halves("variants");
    assert_eq!(p.lists_variants(), ["Standard"]);
    p.types("Lite");
    p.wait(0.05);
    assert_eq!(p.app.offered_variants(), ["Make “Lite”"]);
    p.presses(Key::Enter);
    p.wait(0.05);
    assert_eq!((p.doc().variant(), p.app.is_unsaved()), ("Lite", true));

    p.clicks(50.8, 50.8);
    let usual = p.value();
    p.sets_value("22k");
    assert_eq!((p.doc().variant(), &*p.value()), ("Lite", "22k"));
    p.app.choose_variant("");
    assert_eq!((p.value(), p.has()), (usual.clone(), vec!["Part  R1".to_owned()]));
    p.app.choose_variant("Lite");
    assert_eq!(p.value(), "22k");

    // Taken back and made again.
    p.command('z');
    assert_eq!(p.value(), usual);
    p.app.run(Command::Redo);
    assert_eq!(p.value(), "22k");

    // The board does not know it until it is updated.
    p.presses(Key::Tab);
    assert_eq!((p.doc().is_schematic(), p.doc().variant()), (false, ""));
    p.app.run(Command::Update);
    p.wait(0.05);
    p.presses(Key::Enter);
    p.wait(0.05);
    assert_eq!((p.doc().is_schematic(), p.doc().variant()), (false, "Lite"));
    p.clicks(20.0, 20.0);
    assert_eq!((p.has()[0].as_str(), &*p.value()), ("Part on the front  R1", "22k"));
    p.app.choose_variant("");
    assert_eq!(p.value(), usual);

    // Both files keep it.
    p.command('s');
    assert!(!p.app.is_unsaved());
    for file in ["test.kicad_sch", "test.kicad_pcb"] {
        let mut doc = Document::open(&dir.join(file)).unwrap();
        assert_eq!(doc.variant(), "");
        assert!(doc.choose_variant("Lite") && !doc.choose_variant("Pro"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_value_as_usual_is_no_difference() {
    let (mut p, dir) = Person::with_schematic("variants-usual");
    p.lists_variants();
    p.enters("Lite");
    p.clicks(50.8, 50.8);
    let usual = p.value();
    p.sets_value("22k");
    p.sets_value(&usual);
    let design = &p.doc().pages.as_ref().unwrap().design;
    assert!(design.parts.iter().all(|part| design.difference(part, "Lite").is_none()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn variants_are_copied_renamed_and_deleted() {
    let (mut p, dir) = Person::with_schematic("variants-names");
    p.lists_variants();
    p.enters("Lite");
    p.clicks(50.8, 50.8);
    let usual = p.value();
    p.sets_value("22k");
    p.lists_variants();
    p.types("Pro");
    p.wait(0.05);
    assert_eq!(p.app.offered_variants(), ["Make “Pro”", "Make “Pro” out of “Lite”"]);
    p.presses(Key::Down);
    p.presses(Key::Enter);
    p.wait(0.05);
    assert_eq!((p.doc().variant(), &*p.value()), ("Pro", "22k"));

    // Pro is lit, because it is shown.
    assert_eq!(p.lists_variants(), ["Standard", "Lite", "Pro"]);
    p.presses(Key::F(2));
    p.wait(0.05);
    p.command('a');
    p.enters("Max");
    assert_eq!((p.doc().variant(), &*p.value()), ("Max", "22k"));
    assert_eq!(p.lists_variants(), ["Standard", "Lite", "Max"]);
    p.presses(Key::Delete);
    p.wait(0.05);
    assert_eq!(p.app.offered_variants(), ["Standard", "Lite"]);
    assert_eq!((p.doc().variant(), p.value()), ("", usual));
    p.presses(Key::Escape);
    p.wait(0.05);
    p.command('z');
    assert_eq!(p.lists_variants(), ["Standard", "Lite", "Max"]);
    std::fs::remove_dir_all(dir).unwrap();
}
