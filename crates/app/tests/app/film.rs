//! The moving pictures at the tools.

use crate::person::Person;
use crate::project::board;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::film::Films;
use ecad_app::input::{Event, Key};
use ecad_app::jobs::{Does, Job};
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
    assert_eq!(p.app.film_shown(), Some(Does::Run(Command::Track)));
    assert!(p.app.film_plays());
    // The next one is there at once.
    p.does(Event::Pointer([60.0, 166.0]));
    p.wait(0.05);
    assert_eq!(p.app.film_shown(), Some(Does::Run(Command::Lengths)));
    // It comes to an end by itself.
    p.wait(20.0);
    assert_eq!(p.app.film_shown(), Some(Does::Run(Command::Lengths)));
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
    assert_eq!(p.app.film_shown(), Some(Does::Run(Command::Track)));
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

/// With the list of a job open and the pointer beside it.
fn at_list(p: &mut Person, job: Job) {
    p.does(Event::Pointer([700.0, 790.0]));
    p.app.open_job(Some(job));
    p.wait(0.1);
}

#[test]
fn a_list_shows_what_its_lines_do() {
    let (mut p, dir) = Person::with_schematic("film-list");
    p.does(Event::Resize([1280, 800]));
    at_list(&mut p, Job::Route);
    // The first one after a moment, also without a mouse.
    assert_eq!(p.app.film_shown(), None);
    p.wait(0.5);
    let first = p.app.film_shown();
    assert!(p.app.film_plays());
    p.presses(Key::Down);
    p.wait(0.6);
    assert!(p.app.film_shown().is_some() && p.app.film_shown() != first);
    // It goes with the pointer, and stays when that leaves the list.
    let second = p.app.film_shown();
    p.does(Event::Pointer([400.0, 330.0]));
    p.wait(0.6);
    let third = p.app.film_shown();
    assert!(third.is_some() && third != second);
    p.does(Event::Pointer([1200.0, 700.0]));
    p.wait(0.6);
    assert_eq!(p.app.film_shown(), third);
    // It ends with the list.
    p.presses(Key::Escape);
    p.wait(0.6);
    assert_eq!(p.app.film_shown(), None);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Each line of the lists has one.
#[test]
fn every_job_has_a_picture() {
    let (mut p, dir) = Person::with_schematic("film-jobs");
    p.does(Event::Resize([1280, 800]));
    for job in Job::ALL.into_iter().filter(|j| *j != Job::More) {
        at_list(&mut p, job);
        let mut seen = Vec::new();
        for _ in 0..=job.entries().len() {
            p.wait(0.6);
            // What is still open there comes first and has none.
            if let Some(does) = p.app.film_shown().filter(|d| !seen.contains(d)) {
                seen.push(does);
            }
            p.presses(Key::Down);
        }
        let all: Vec<Does> = job.entries().iter().map(|e| e.does).collect();
        assert_eq!(seen, all, "{job:?}");
        p.app.open_job(None);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Those who don't want them see the list alone.
#[test]
fn a_list_can_do_without_pictures() {
    let (mut p, dir) = Person::with_schematic("film-list-off");
    p.app.set_prefs(Prefs { films: Some(Films::Off), ..Prefs::default() });
    at_list(&mut p, Job::Place);
    p.wait(1.0);
    assert_eq!(p.app.film_shown(), None);
    std::fs::remove_dir_all(dir).unwrap();
}
