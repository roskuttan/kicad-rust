//! People who know another tool.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::{Key, Mods};
use ecad_app::origin::Origin;
use ecad_app::prefs::Prefs;
use ecad_app::search;
use ecad_app::update::BLANK;
use ecad_board::Board;
use ecad_guide::{Block, courses, lessons};

impl Person {
    fn knows(mut self, origin: Origin) -> Person {
        self.app.set_prefs(Prefs { origin: Some(origin), ..Prefs::default() });
        self
    }

    fn letters(&mut self, all: &str) {
        for c in all.chars() {
            self.presses(Key::Letter(c));
        }
    }

    fn finds(&self, query: &str) -> Vec<(String, String)> {
        let found = search::find(self.app.doc.as_ref(), &self.app.names(), query);
        found.into_iter().map(|e| (e.title, e.also)).collect()
    }

    fn wires(&self) -> usize {
        self.doc().pages.as_ref().unwrap().page().lines.len()
    }
}

fn on_board(origin: Origin) -> Person {
    Person::at(Document::new("board.kicad_pcb".into(), Board::parse(BLANK).unwrap())).knows(origin)
}

/// R3 with nothing on its pin 2 at 55.88, 101.6.
fn on_page(name: &str, origin: Origin) -> Person {
    let (mut p, _) = Person::with_schematic(name);
    p.app.run(Command::NextSheet);
    p.wait(1.0);
    p.knows(origin)
}

#[test]
fn one_letter_after_the_other_as_in_altium() {
    let mut p = on_page("altium", Origin::Altium);
    let before = p.wires();
    p.letters("pw");
    p.clicks(55.88, 101.6);
    p.clicks(66.04, 101.6);
    p.clicks(66.04, 101.6);
    assert_eq!(p.wires(), before + 1);
    p.presses(Key::Escape);
    // Letters that mean nothing together do nothing, also not what the last one does alone.
    p.letters("pu");
    assert_eq!(p.app.prefs.unit, Prefs::default().unit);
    // Escape forgets what was begun, and nothing else.
    p.clicks(50.8, 101.6);
    assert_eq!(p.has(), ["Part  R3"]);
    p.letters("p");
    p.wait(0.1);
    p.presses(Key::Escape);
    assert_eq!(p.has(), ["Part  R3"]);
    p.letters("q");
    assert_ne!(p.app.prefs.unit, Prefs::default().unit);
}

#[test]
fn a_part_turns_with_the_key_one_knows() {
    let mut p = on_page("turns", Origin::Altium);
    p.clicks(50.8, 101.6);
    assert_eq!(p.app.keys_for(Command::Turn), "R");
    p.letters("mm");
    assert_eq!(p.app.keys_for(Command::Turn), "Space");
    let turned = |p: &Person| -> Vec<_> {
        p.doc().pages.as_ref().unwrap().page().symbols.iter().map(|s| s.turn).collect()
    };
    let before = turned(&p);
    p.presses(Key::Space);
    p.clicks(50.8, 101.6);
    assert_ne!(turned(&p), before);
}

#[test]
fn the_keys_that_are_shown_are_those_that_work() {
    let p = on_board(Origin::Altium);
    assert_eq!(p.app.keys_for(Command::Zone), "P G");
    // It has no key of its own there, and M begins something else.
    let p = on_board(Origin::KiCad);
    assert_eq!(p.app.keys_for(Command::Zone), "Ctrl Shift Z");
    // D moves there.
    assert_eq!(p.app.keys_for(Command::Move), "D");
    assert_eq!(p.app.keys_for(Command::Redo), "");
    assert_eq!(on_board(Origin::Here).app.keys_for(Command::Redo), "Ctrl Shift Z");
}

#[test]
fn eagle_has_its_function_keys() {
    let mut p = on_board(Origin::Eagle);
    let before = p.app.camera.scale();
    p.presses(Key::F(3));
    p.wait(1.0);
    assert!(p.app.camera.scale() > before * 1.4);
    p.does(ecad_app::input::Event::Mods(Mods { alt: true, ..Mods::default() }));
    p.presses(Key::F(2));
    p.wait(2.0);
    assert!(p.app.camera.scale() < before * 1.1);
}

#[test]
fn commands_are_found_by_the_names_of_other_tools() {
    let p = on_board(Origin::Here);
    let first = |p: &Person, q: &str| p.finds(q).remove(0);
    let zone = Command::Zone.name().to_owned();
    assert_eq!(first(&p, "polygon pour"), (zone.clone(), "Polygon Pour in Altium".to_owned()));
    assert_eq!(first(&p, "ground plane"), (zone.clone(), "Ground plane".to_owned()));
    // The names of the tool that one knows come first.
    assert_eq!(first(&on_board(Origin::Eagle), "polygon").0, zone);
    assert_eq!(first(&on_board(Origin::Eagle), "ratsnest").1, "Ratsnest in EAGLE");
    // What is found by its own name does not need another.
    assert_eq!(first(&p, "undo"), ("Undo".to_owned(), String::new()));
}

#[test]
fn lessons_and_courses_name_keys_of_commands_that_exist() {
    let mut said: Vec<&str> = Vec::new();
    for l in lessons() {
        said.push(&l.short);
        said.extend(l.blocks.iter().filter_map(|b| match b {
            Block::Text(t) | Block::Rule(t) | Block::Try(t) => Some(t.as_str()),
            _ => None,
        }));
    }
    said.extend(courses().iter().flat_map(|c| &c.tasks).map(|t| t.says.as_str()));
    let mut named = 0;
    for text in said {
        for rest in text.split('{').skip(1) {
            let name = rest.split_once('}').expect("a closing brace").0;
            assert!(Command::ALL.iter().any(|c| format!("{c:?}") == name), "{name}");
            named += 1;
        }
    }
    assert!(named >= 7);
    let (known, own) = (on_page("lessons", Origin::Altium), on_page("lessons", Origin::Here));
    assert_eq!(known.app.names().with_keys("Press {Part}, then {Wire}."), "Press P P, then P W.");
    assert_eq!(own.app.names().with_keys("Press {Part}."), "Press A.");
}

#[test]
fn what_belongs_to_the_other_half_is_found_too_and_so_are_lessons() {
    let (p, _) = Person::with_schematic("other-half");
    let of = |q: &str| p.finds(q);
    assert!(of("fill").iter().any(|(_, also)| also.contains("On the board")), "{:?}", of("fill"));
    let via = &lessons().iter().find(|l| l.id == "via").unwrap().title;
    assert!(of("via").iter().any(|(title, _)| title == via));
}
