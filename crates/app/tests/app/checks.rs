//! Mistakes in schematics.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::input::Key;
use std::time::Duration;

impl Person {
    /// The messages for the schematic as it is now.
    fn hears_of_mistakes(&mut self) -> Vec<String> {
        // Starts to look, if there is something new.
        self.wait(0.01);
        while self.app.checks.found().is_none() {
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
        self.app.checks.found().unwrap().iter().map(|f| f.message.clone()).collect()
    }
}

#[test]
fn mistakes_come_and_go_with_changes() {
    let (mut p, dir) = Person::with_schematic("checks");
    let before = p.hears_of_mistakes();
    p.clicks(50.8, 50.8);
    p.presses(Key::Delete);
    let after = p.hears_of_mistakes();
    assert_ne!(before, after);
    p.app.run(Command::Undo);
    assert_eq!(p.hears_of_mistakes(), before);

    // One click goes to the place, also on another sheet.
    p.presses(Key::F(7));
    assert!(p.app.checks.open);
    let count = before.len();
    assert!(count > 0);
    for i in 0..count {
        p.app.show_finding(i);
        let f = &p.app.checks.found().unwrap()[i];
        assert_eq!(p.doc().pages.as_ref().unwrap().sheet, f.sheet.unwrap(), "{}", f.message);
        assert!(!p.doc().selection.is_empty(), "{}", f.message);
    }
    p.presses(Key::F(7));
    assert!(!p.app.checks.open);
    std::fs::remove_dir_all(dir).unwrap();
}
