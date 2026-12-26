//! Whole folders of other programs that are dropped on the window.

use crate::arrival::altium;
use crate::person::Person;
use ecad_app::app::{App, Request};
use ecad_app::input::{Event, Key};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// An empty window, and a new folder for files.
fn start(name: &str) -> (Person, PathBuf) {
    let dir = std::env::temp_dir().join(format!("ecad-bring-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("Old")).unwrap();
    let mut p = Person { app: App::new([1200, 800], 1.0, Arc::new(|| {})), now: 0.0 };
    p.app.own_parts = Some(dir.join("own"));
    (p, dir)
}

fn waits(p: &mut Person) {
    while p.app.is_bringing() || p.app.is_loading() || p.app.is_loading_other() {
        std::thread::sleep(Duration::from_millis(2));
        p.wait(0.01);
    }
    p.wait(0.1);
}

#[test]
fn a_folder_comes_over_with_one_button() {
    let (mut p, dir) = start("all");
    let old = dir.join("Old");
    fs::create_dir_all(old.join("Lamp")).unwrap();
    fs::write(old.join("Lamp/Lamp.PcbDoc"), altium(false)).unwrap();
    fs::write(old.join("Clock.PcbDoc"), altium(true)).unwrap();
    fs::write(old.join("Radio.dip"), "something").unwrap();
    p.does(Event::File(old.clone()));
    waits(&mut p);
    // Nothing happens before one says so.
    assert!(p.app.brought().is_none() && !dir.join("Old (imported)").exists());
    p.presses(Key::Enter);
    waits(&mut p);
    let done = p.app.brought().unwrap();
    let projects: Vec<PathBuf> = done.projects().map(|d| d.project.clone()).collect();
    let new = dir.join("Old (imported)");
    assert_eq!(projects, [new.join("Clock/Clock.kicad_pro"), new.join("Lamp/Lamp.kicad_pro")]);
    let notes = fs::read_to_string(new.join("import-notes.txt")).unwrap();
    assert!(notes.contains("Files of DipTrace, which cannot be brought over yet: Radio.dip"));
    // The keys are for the page.
    p.presses(Key::Delete);
    assert!(p.app.brought().is_some());
    p.presses(Key::Escape);
    p.wait(0.1);
    assert!(p.app.brought().is_none() && p.app.doc.is_none());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_folder_that_needs_nothing_done_is_opened() {
    let (mut p, dir) = start("own");
    let board = dir.join("Old/Lamp.kicad_pcb");
    fs::write(&board, "(kicad_pcb (version 20241229) (generator \"test\"))").unwrap();
    p.does(Event::File(dir.join("Old")));
    waits(&mut p);
    assert_eq!(p.doc().path, board);

    fs::create_dir_all(dir.join("Empty")).unwrap();
    p.does(Event::File(dir.join("Empty")));
    waits(&mut p);
    let said = p.app.notice.as_ref().unwrap();
    assert!(
        said.error && said.text == "There are no designs or libraries in Empty",
        "{}",
        said.text
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn escape_leaves_the_folder_alone() {
    let (mut p, dir) = start("no");
    // Two of them, as one alone comes over at once.
    fs::write(dir.join("Old/Lamp.PcbDoc"), altium(false)).unwrap();
    fs::write(dir.join("Old/Clock.PcbDoc"), altium(true)).unwrap();
    p.does(Event::File(dir.join("Old")));
    waits(&mut p);
    p.presses(Key::Escape);
    p.wait(0.1);
    p.presses(Key::Enter);
    waits(&mut p);
    assert!(p.app.brought().is_none() && !dir.join("Old (imported)").exists());
    assert!(!p.app.requests.iter().any(|r| matches!(r, Request::Show(_))));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_folder_with_one_design_is_opened_at_once() {
    let (mut p, dir) = start("one");
    fs::write(dir.join("Old/Lamp.PcbDoc"), altium(false)).unwrap();
    p.does(Event::File(dir.join("Old")));
    waits(&mut p);
    let new = dir.join("Old (imported)/Lamp");
    assert!(p.app.brought().is_none());
    assert_eq!(p.doc().path, new.join("Lamp.kicad_pcb"));
    // The old file stays as it was.
    assert_eq!(fs::read(dir.join("Old/Lamp.PcbDoc")).unwrap(), altium(false));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_folder_with_a_design_and_more_is_shown_and_enter_goes_on() {
    let (mut p, dir) = start("more");
    fs::write(dir.join("Old/Lamp.PcbDoc"), altium(false)).unwrap();
    fs::write(dir.join("Old/Radio.dip"), "something").unwrap();
    p.does(Event::File(dir.join("Old")));
    waits(&mut p);
    assert!(!dir.join("Old (imported)").exists());
    p.presses(Key::Enter);
    waits(&mut p);
    assert!(p.app.brought().is_some());
    p.presses(Key::Enter);
    waits(&mut p);
    assert_eq!(p.doc().path, dir.join("Old (imported)/Lamp/Lamp.kicad_pcb"));
    fs::remove_dir_all(&dir).unwrap();
}
