//! Nothing that one does may hold the window.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::{Document, Target};
use ecad_app::input::Key;
use std::path::Path;
use std::time::{Duration, Instant};

/// How long one waits at most without taking it for waiting.
const PATIENCE: f64 = 150.0;

fn settle(p: &mut Person) {
    while p.app.is_loading() || p.app.is_loading_other() {
        std::thread::sleep(Duration::from_millis(2));
        p.wait(0.02);
    }
    p.wait(0.5);
}

/// The longest time in milliseconds that the window was held by this command, and until the work
/// that it started was done.
fn held(p: &mut Person, command: Command) -> f64 {
    let from = Instant::now();
    p.app.run(command);
    let mut longest = from.elapsed().as_secs_f64() * 1e3;
    let end = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < end {
        let from = Instant::now();
        p.now += 0.016;
        p.app.update([], p.now);
        longest = longest.max(from.elapsed().as_secs_f64() * 1e3);
        std::thread::sleep(Duration::from_millis(2));
    }
    longest
}

/// Runs each command on the files listed in the file `ECAD_FILES`, with a part selected.
#[test]
#[ignore = "needs large designs"]
fn no_command_holds_the_window() {
    let list = std::env::var("ECAD_FILES").expect("ECAD_FILES names a file with paths");
    let mut slow = Vec::new();
    for file in std::fs::read_to_string(list).unwrap().lines() {
        let open = || {
            let mut p = Person::at(Document::open(Path::new(file)).unwrap());
            settle(&mut p);
            p
        };
        let name = Path::new(file).file_name().unwrap().to_string_lossy();
        let mut p = open();
        for &command in Command::ALL {
            if !command.fits(p.app.doc.as_ref()) {
                continue;
            }
            if p.doc().selection.is_empty() {
                p.app.select(vec![Target::Part(0)]);
                p.wait(0.05);
            }
            let ms = held(&mut p, command);
            if ms > PATIENCE {
                println!("{name}: {command:?} {ms:.0} ms");
                slow.push(command);
            }
            // Leaves whatever was opened.
            for _ in 0..3 {
                p.presses(Key::Escape);
            }
            p.app.question = None;
            if p.app.is_unsaved() || p.app.is_loading() {
                p = open();
            }
        }
    }
    assert!(slow.is_empty(), "{slow:?}");
}
