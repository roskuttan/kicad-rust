//! Whoever has never seen the app finds every job on the screen.

use crate::person::Person;
use crate::update::library;
use ecad_app::app::Command;
use ecad_app::input::Key;
use ecad_app::jobs::{Does, Job};

#[test]
fn nothing_is_only_behind_a_key() {
    let shown: Vec<Command> = Job::commands().collect();
    // These have a button with their name at the left.
    use Command::{Arc, BoardText, Bus, Circle, Line, Pointer, Polygon, Rectangle, Text};
    let tools = [Arc, BoardText, Bus, Circle, Line, Pointer, Polygon, Rectangle, Text];
    let hidden = Command::ALL.iter().filter(|c| !shown.contains(c) && !tools.contains(c));
    assert_eq!(hidden.collect::<Vec<_>>(), Vec::<&Command>::new());
}

#[test]
fn the_simulation_is_where_one_looks_for_it() {
    let own = |j: Job| j.entries().iter().map(|e| e.does).collect::<Vec<_>>();
    for c in [Command::Live, Command::Simulate, Command::Analyzer] {
        assert!(own(Job::Simulate).contains(&Does::Run(c)));
    }
    let (mut p, dir) = Person::with_schematic("jobs-order");
    // From one list to the next with the arrows, and out again.
    p.app.open_job(Some(Job::Check));
    p.wait(0.05);
    p.presses(Key::Right);
    p.wait(0.05);
    assert!(p.app.in_window());
    // Nothing runs on a board that is not there yet.
    p.presses(Key::Enter);
    p.wait(0.05);
    assert!(p.app.in_window() && p.doc().is_schematic());
    p.presses(Key::Escape);
    p.wait(0.05);
    assert!(!p.app.in_window());
    std::fs::remove_dir_all(dir).unwrap();
}

/// From an open schematic to a placed and then routed board, only with what is in the lists.
#[test]
fn placing_from_the_schematic_lays_no_tracks() {
    let (mut p, dir) = Person::with_schematic("jobs-place");
    library(&dir);
    crate::update::gives_footprints(&mut p);
    p.waits_for_the_path();
    p.app.open_job(Some(Job::Place));
    p.wait(0.05);
    // The first line says what is open there.
    p.presses(Key::Down);
    p.presses(Key::Enter);
    p.waits_until("the parts are placed", |p| {
        !p.doc().is_schematic() && !p.doc().board.shapes.is_empty()
    });
    p.waits_until("all is known", |p| p.app.layouts_wait() == Some((false, true)));
    let board = &p.doc().board;
    assert!(!board.footprints.is_empty() && board.tracks.is_empty() && board.vias.is_empty());
    let places = |p: &Person| {
        let all = p.doc().board.footprints.iter();
        all.map(|f| f.transform.translate).collect::<Vec<_>>()
    };
    let placed = places(&p);
    p.app.run(Command::Route);
    p.waits_until("it is routed", |p| !p.doc().board.tracks.is_empty());
    assert_eq!(places(&p), placed);
    std::fs::remove_dir_all(dir).unwrap();
}
