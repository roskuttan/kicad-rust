//! The moving pictures at the tools.

use crate::person::Person;
use crate::project::board;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::film::Films;
use ecad_app::input::Event;
use ecad_app::prefs::Prefs;
use std::sync::atomic::Ordering;

/// With the pointer on the second tool, the first below the line.
fn on_a_tool(name: &str) -> Person {
    let file = std::env::temp_dir().join(format!("ecad-{name}-{}.kicad_pcb", std::process::id()));
    std::fs::write(&file, board()).unwrap();
    let mut p = Person::at(Document::open(&file).unwrap());
    std::fs::remove_file(file).unwrap();
    p.does(Event::Resize([1280, 800]));
    p.does(Event::Pointer([60.0, 136.0]));
    p
}

#[test]
fn a_tool_shows_how_it_works() {
    let mut p = on_a_tool("film-tool");
    assert_eq!(p.app.film_shown(), None);
    assert!(p.app.next_change().is_some_and(|t| t < 1.0));
    p.wait(0.6);
    assert_eq!(p.app.film_shown(), Some(Command::Track));
    assert!(p.app.film_plays());
    // The next one is there at once.
    p.does(Event::Pointer([60.0, 166.0]));
    p.wait(0.05);
    assert_eq!(p.app.film_shown(), Some(Command::Lengths));
    // It comes to an end by itself.
    p.wait(20.0);
    assert_eq!(p.app.film_shown(), Some(Command::Lengths));
    assert!(!p.app.film_plays());
    p.does(Event::Pointer([700.0, 400.0]));
    p.wait(0.05);
    assert_eq!(p.app.film_shown(), None);
}

#[test]
fn pictures_stand_still_or_stay_away() {
    let mut p = on_a_tool("film-still");
    // The system says so.
    p.app.wants_calm.store(true, Ordering::Relaxed);
    assert_eq!(p.app.films(), Films::Still);
    p.wait(1.5);
    assert_eq!(p.app.film_shown(), Some(Command::Track));
    assert!(!p.app.film_plays());
    // What somebody chose counts more.
    p.app.set_prefs(Prefs { films: Some(Films::Moving), ..Prefs::default() });
    p.wait(0.1);
    assert!(p.app.film_plays());
    p.app.set_prefs(Prefs { films: Some(Films::Off), ..Prefs::default() });
    p.wait(0.1);
    assert_eq!(p.app.film_shown(), None);
    assert!(!p.app.film_plays());
}

/// Each tool has one, on boards and on pages.
#[test]
fn every_tool_has_a_picture() {
    let (mut p, dir) = Person::with_schematic("film-all");
    p.does(Event::Resize([1280, 800]));
    let seen = |p: &mut Person, tools: usize| {
        for i in 0..tools {
            let y = 97 + 30 * i + if i > 0 { 9 } else { 0 };
            p.does(Event::Pointer([60.0, y as f64]));
            p.wait(0.6);
            assert!(p.app.film_shown().is_some(), "tool {i} of {tools}");
        }
    };
    seen(&mut p, 8);
    std::fs::remove_dir_all(dir).unwrap();
    seen(&mut on_a_tool("film-each"), 11);
}
