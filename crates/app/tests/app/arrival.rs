//! Designs of other programs.

use crate::person::Person;
use ecad_altium::Compound;
use ecad_app::app::{App, Request};
use ecad_app::input::{Event, Key};
use ecad_formats::Level;
use std::path::PathBuf;
use std::sync::Arc;

fn record(text: &str) -> Vec<u8> {
    let mut out = (text.len() as u32 + 1).to_le_bytes().to_vec();
    out.extend(text.as_bytes());
    out.push(0);
    out
}

/// A board of Altium with one part, and with an edge if it is `closed`.
pub fn altium(closed: bool) -> Vec<u8> {
    let mut board = "|RECORD=Board|ORIGINX=0mil|ORIGINY=0mil".to_owned();
    if closed {
        for (i, [x, y]) in [[0, 0], [2000, 0], [2000, 1000], [0, 1000]].iter().enumerate() {
            board += &format!("|KIND{i}=0|VX{i}={x}mil|VY{i}={y}mil");
        }
    }
    let part = "|LAYER=TOP|X=500mil|Y=500mil|ROTATION=0|PATTERN=SOT23|SOURCEDESIGNATOR=Q7|UNIQUEID=ABCDEFGH";
    let one = || 1u32.to_le_bytes().to_vec();
    let streams = [
        ("Board6/Header", one()),
        ("Board6/Data", record(&board)),
        ("Components6/Header", one()),
        ("Components6/Data", record(part)),
    ];
    let streams = streams.map(|(path, data)| (path.to_owned(), data));
    Compound::new(streams).write().unwrap()
}

/// An empty window on which a file is dropped, and its folder.
fn drops(name: &str, closed: bool) -> (Person, PathBuf) {
    let folder = std::env::temp_dir().join(format!("ecad-arrival-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("Lamp.PcbDoc");
    std::fs::write(&file, altium(closed)).unwrap();
    let mut p = Person { app: App::new([1200, 800], 1.0, Arc::new(|| {})), now: 0.0 };
    p.does(Event::File(file));
    while p.app.is_loading() || p.app.is_loading_other() {
        std::thread::sleep(std::time::Duration::from_millis(1));
        p.wait(0.01);
    }
    (p, folder)
}

#[test]
fn a_design_of_another_program_becomes_a_project() {
    let (mut p, folder) = drops("notes", false);
    let board = folder.join("Lamp").join("Lamp.kicad_pcb");
    assert_eq!(p.doc().path, board);
    assert_eq!(p.app.recent, [board]);
    assert_eq!(p.doc().board.footprints[0].reference(), "Q7");

    // A page says what is missing, and keeps the board from hearing the keys.
    let missing = "The board's outline, which the file does not have";
    let report = p.app.import_report().unwrap();
    assert!(report.notes.iter().any(|n| n.level == Level::Lost && n.text == missing));
    let kept = std::fs::read_to_string(folder.join("Lamp").join("import-notes.txt")).unwrap();
    assert!(kept.contains(missing));
    p.presses(Key::Delete);
    assert!(p.app.import_report().is_some());
    p.presses(Key::Escape);
    p.wait(0.1);
    assert!(p.app.import_report().is_none());
    assert!(!p.app.requests.iter().any(|r| matches!(r, Request::Show(_))));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_second_one_does_not_touch_the_first() {
    let (first, folder) = drops("twice", true);
    let file = first.doc().path.clone();
    let before = std::fs::read(&file).unwrap();
    let (second, _) = drops("twice", true);
    assert_eq!(second.doc().path, folder.join("Lamp 2").join("Lamp.kicad_pcb"));
    assert_eq!(std::fs::read(&file).unwrap(), before);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_file_that_is_no_design_is_refused() {
    let folder = std::env::temp_dir().join(format!("ecad-arrival-no-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("letter.PcbDoc");
    std::fs::write(&file, "Dear reader").unwrap();
    let mut p = Person { app: App::new([1200, 800], 1.0, Arc::new(|| {})), now: 0.0 };
    p.does(Event::File(file));
    while p.app.is_loading() {
        std::thread::sleep(std::time::Duration::from_millis(1));
        p.wait(0.01);
    }
    assert!(p.app.doc.is_none() && p.app.notice.as_ref().unwrap().error);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    std::fs::remove_dir_all(&folder).unwrap();
}
