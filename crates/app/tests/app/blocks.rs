//! Parts that become a block, and blocks that are used again.

use crate::person::Person;
use ecad_app::input::{Event, Key, Mods};

impl Person {
    fn opens_blocks(&mut self) {
        self.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
        self.presses(Key::Letter('b'));
        self.does(Event::Mods(Mods::default()));
        self.wait(0.05);
    }

    fn sheets(&self) -> Vec<String> {
        let pages = self.doc().pages.as_ref().unwrap();
        (0..pages.design.sheets.len()).map(|s| pages.sheet_name(s).to_owned()).collect()
    }
}

#[test]
fn parts_become_a_block_that_can_be_used_again() {
    let (mut p, dir) = Person::with_schematic("blocks");
    let (sheets, parts) = (p.sheets(), p.parts());
    p.clicks(76.2, 50.8);
    p.opens_blocks();
    assert_eq!(p.app.offered_blocks(), ["Turn 1 selected part into a block"]);
    // It needs a name.
    p.presses(Key::Enter);
    p.wait(0.05);
    assert_eq!(p.sheets(), sheets);
    p.types("Filter");
    p.wait(0.05);
    assert_eq!(p.app.offered_blocks(), ["Turn 1 selected part into “Filter”"]);
    p.presses(Key::Enter);
    p.wait(0.05);
    assert!(p.app.offered_blocks().is_empty());
    assert_eq!(p.sheets().len(), sheets.len() + 1);
    assert_eq!(p.has(), ["Sheet  Filter"]);
    // One key does it as well.
    p.command('d');
    assert_eq!((p.sheets().len(), p.has()), (sheets.len() + 2, vec!["Sheet  Filter 2".to_owned()]));
    p.command('z');
    assert_eq!(p.sheets().len(), sheets.len() + 1);

    let file = dir.join("Filter.kicad_sch");
    assert!(!file.exists());

    // Taken back, it leaves no file behind.
    p.command('z');
    assert_eq!((p.sheets(), p.parts()), (sheets.clone(), parts));
    p.command('s');
    assert!(!file.exists());
    p.app.run(ecad_app::app::Command::Redo);
    p.command('s');
    assert!(file.exists() && !p.app.is_unsaved());

    // Once more, with parts of its own.
    p.presses(Key::Escape);
    p.presses(Key::Escape);
    p.points(76.2, 120.0);
    p.opens_blocks();
    p.types("filt");
    p.wait(0.05);
    assert_eq!(p.app.offered_blocks()[0], "Filter");
    p.presses(Key::Enter);
    p.wait(0.05);
    assert_eq!(p.sheets().len(), sheets.len() + 2);
    p.command('s');
    let q = ecad_app::document::Document::open(&dir.join("test.kicad_sch")).unwrap();
    assert_eq!(q.pages.unwrap().design.sheets.len(), sheets.len() + 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_supply_is_worked_out_while_one_types() {
    let (mut p, dir) = Person::with_schematic("supply");
    p.points(150.0, 150.0);
    p.opens_blocks();
    p.types("12v to 3.3v 1a");
    p.wait(0.05);
    assert_eq!(p.app.offered_blocks(), ["3.3 V supply"]);
    let before = p.sheets().len();
    p.presses(Key::Enter);
    p.wait(0.05);
    assert_eq!(p.sheets().len(), before + 1);
    // What cannot be done is not offered, and Enter helps on.
    p.opens_blocks();
    p.presses(Key::Escape);
    p.presses(Key::Escape);
    p.opens_blocks();
    p.types("3v to 5v");
    p.wait(0.05);
    assert_eq!(p.app.offered_blocks(), ["Supply"]);
    p.presses(Key::Enter);
    p.wait(0.05);
    assert_eq!(p.app.offered_blocks(), ["3.3 V supply"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn blocks_are_found_among_the_parts() {
    let (mut p, dir) = Person::with_schematic("blocks-chooser");
    p.points(150.0, 150.0);
    let before = p.sheets().len();
    p.presses(Key::Letter('a'));
    p.wait(0.05);
    assert!(p.app.is_choosing_part());
    p.types("12v to 3.3v 1a");
    p.wait(0.05);
    assert_eq!(p.app.offered_parts()[0], "3.3 V supply");
    p.presses(Key::Enter);
    p.wait(0.05);
    assert!(!p.app.is_choosing_part() && p.app.offered_blocks().is_empty());
    assert_eq!(p.sheets().len(), before + 1);
    // Whoever looks for a part still gets it, though a block has such a name too.
    p.presses(Key::Escape);
    p.presses(Key::Letter('a'));
    p.wait(0.05);
    p.types("r");
    p.wait(0.05);
    assert!(!p.app.offered_parts().iter().any(|n| n.contains("supply")));
    p.command('z');
    std::fs::remove_dir_all(dir).unwrap();
}
