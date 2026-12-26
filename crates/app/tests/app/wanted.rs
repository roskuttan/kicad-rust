//! What a person wants of the tracks that are laid by themselves.

use crate::auto::BOARD;
use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::{Button, Event, Key};
use ecad_autoroute::wishes::Wishes;
use std::path::PathBuf;

/// A board on the disk with the panel open, and its folder.
fn person(name: &str) -> (Person, PathBuf) {
    let dir = std::env::temp_dir().join(format!("ecad-wanted-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.kicad_pcb"), BOARD).unwrap();
    let mut p = Person::at(Document::open(&dir.join("a.kicad_pcb")).unwrap());
    p.app.run(Command::Wanted);
    p.wait(0.3);
    (p, dir)
}

/// The nets that have tracks.
fn laid(p: &Person) -> Vec<String> {
    let board = &p.doc().board;
    let mut out: Vec<_> =
        board.tracks.iter().map(|t| board.nets[t.net.0 as usize].clone()).collect();
    out.sort();
    out.dedup();
    out
}

#[test]
fn a_net_that_is_left_to_the_person_gets_no_tracks() {
    let (mut p, dir) = person("skip");
    // The right pad of the left part, and then the third tick for it.
    p.clicks(15.0, 10.0);
    p.wait(0.1);
    assert_eq!(p.app.wishes(), &Wishes::default());
    // "Leave them to me"
    p.does(Event::Pointer([200.0, 264.0]));
    p.does(Event::Press(Button::Left));
    p.does(Event::Release(Button::Left));
    p.wait(0.1);
    let wished = Wishes { skip: vec!["/A".into()], ..Wishes::default() };
    assert_eq!(p.app.wishes(), &wished);

    p.app.run(Command::Route);
    p.waits_for_tracks();
    assert_eq!(laid(&p), ["GND"]);

    // It is kept beside the board, where KiCad keeps it too, and is there the next time.
    let kept = std::fs::read_to_string(dir.join("a.kicad_pro")).unwrap();
    assert!(kept.contains("ROUTE_SKIP"), "{kept}");
    let mut again = Person::at(Document::open(&dir.join("a.kicad_pcb")).unwrap());
    assert_eq!(again.app.wishes(), &wished);
    // Wanting nothing any more leaves nothing behind.
    again.app.wish(Wishes::default());
    let kept = std::fs::read_to_string(dir.join("a.kicad_pro")).unwrap();
    assert!(!kept.contains("ROUTE_"), "{kept}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wishes_of_a_board_without_a_file_wait_until_it_is_saved() {
    let board = ecad_board::Board::parse(BOARD).unwrap();
    let mut p = Person::at(Document::new("nowhere/a.kicad_pcb".into(), board));
    p.app.run(Command::Wanted);
    let wished = Wishes { skip: vec!["GND".into()], ..Wishes::default() };
    p.app.wish(wished.clone());
    // Opened again, it is still what was asked for.
    p.app.run(Command::Wanted);
    p.app.run(Command::Wanted);
    p.wait(0.1);
    assert_eq!(p.app.wishes(), &wished);
    p.app.run(Command::Route);
    p.waits_for_tracks();
    assert_eq!(laid(&p), ["/A"]);
}

#[test]
fn a_typed_width_is_for_the_nets_that_are_selected() {
    let (mut p, dir) = person("width");
    p.clicks(15.0, 10.0);
    p.clicks_button("wished width");
    p.types("0,6");
    p.presses(Key::Enter);
    p.wait(0.1);
    let wished = Wishes { widths: vec![("/A".into(), 0.6)], ..Wishes::default() };
    assert_eq!(p.app.wishes(), &wished);
    p.app.run(Command::Route);
    p.waits_for_tracks();
    let board = &p.doc().board;
    let of_a = board.tracks.iter().filter(|t| board.nets[t.net.0 as usize] == "/A");
    let widest = of_a.map(|t| t.width).max();
    assert_eq!(widest, Some(600_000));

    // An empty field goes back to the usual, also when one clicks on something else.
    p.clicks(15.0, 10.0);
    p.clicks_button("wished width");
    p.command('a');
    p.presses(Key::Backspace);
    p.clicks(5.0, 5.0);
    p.wait(0.1);
    assert_eq!(p.app.wishes(), &Wishes::default());
    // What is no width changes nothing.
    p.clicks(15.0, 10.0);
    p.clicks_button("wished width");
    p.types("wide");
    p.presses(Key::Enter);
    assert_eq!(p.app.wishes(), &Wishes::default());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ground_areas_can_be_left_without_vias_of_their_own() {
    let (mut p, dir) = person("ground");
    p.does(Event::Pointer([200.0, 500.0]));
    p.does(Event::Wheel(-50.0));
    p.wait(0.5);
    p.clicks_button("ground vias");
    p.wait(0.1);
    assert!(p.app.wishes().no_ground_vias);
    p.wait(0.5);
    p.clicks_button("ground vias");
    p.wait(0.1);
    assert_eq!(p.app.wishes(), &Wishes::default());
    std::fs::remove_dir_all(dir).unwrap();
}
