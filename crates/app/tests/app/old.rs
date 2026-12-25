//! Schematics of KiCad 5 and older.

use crate::person::Person;
use ecad_app::app::App;
use ecad_app::document::Document;
use ecad_app::input::Key;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ecad-app-old-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../legacy/tests/data");
    for file in std::fs::read_dir(from).unwrap().map(|f| f.unwrap().path()) {
        std::fs::copy(&file, dir.join(file.file_name().unwrap())).unwrap();
    }
    dir
}

fn opens(file: &Path) -> Person {
    let mut p = Person { app: App::new([1200, 800], 1.0, Arc::new(|| {})), now: 0.0 };
    p.app.open(file.to_owned());
    while p.app.is_loading() || p.app.is_loading_other() {
        std::thread::sleep(std::time::Duration::from_millis(1));
        p.wait(0.01);
    }
    p
}

#[test]
fn saving_writes_new_files_and_leaves_the_old_ones() {
    let dir = folder("save");
    let old = std::fs::read(dir.join("small.sch")).unwrap();
    let mut p = opens(&dir.join("small.sch"));
    assert_eq!(p.doc().path, dir.join("small.kicad_sch"));
    assert!(!p.app.is_unsaved(), "only looking at it asks for nothing");
    assert_eq!(p.app.recent, [dir.join("small.sch")]);
    assert!(!dir.join("small.kicad_sch").exists());
    p.command('s');
    p.wait(0.1);
    for new in ["small.kicad_sch", "small_part.kicad_sch"] {
        Document::open(&dir.join(new)).unwrap();
    }
    assert_eq!(std::fs::read(dir.join("small.sch")).unwrap(), old);
    // From now on that is the schematic.
    let p = opens(&dir.join("small.sch"));
    assert!(!p.doc().pages.as_ref().unwrap().design.is_converted);
    assert_eq!(p.app.recent, [dir.join("small.kicad_sch")]);
}

#[test]
fn files_that_are_there_are_not_written_over_unasked() {
    let dir = folder("ask");
    std::fs::write(dir.join("small_part.kicad_sch"), "mine").unwrap();
    let mut p = opens(&dir.join("small.sch"));
    p.command('s');
    p.wait(0.1);
    assert!(p.app.question.is_some());
    p.presses(Key::Escape);
    p.wait(0.1);
    assert_eq!(std::fs::read_to_string(dir.join("small_part.kicad_sch")).unwrap(), "mine");
    assert!(!dir.join("small.kicad_sch").exists());
}

#[test]
fn a_board_finds_its_old_schematic() {
    let dir = folder("board");
    std::fs::write(dir.join("small.kicad_pcb"), crate::project::board()).unwrap();
    let mut p = opens(&dir.join("small.kicad_pcb"));
    p.presses(Key::Tab);
    assert!(p.doc().is_schematic());
}
