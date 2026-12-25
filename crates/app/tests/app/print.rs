//! Drawings of schematics and boards for paper.

use crate::person::Person;
use crate::project::board;
use ecad_app::app::Request;
use ecad_app::document::Document;
use ecad_app::input::Key;
use std::path::{Path, PathBuf};

impl Person {
    /// Prints with what is chosen, and gives what is shown then.
    fn prints(&mut self) -> Option<PathBuf> {
        self.command('p');
        self.wait(0.05);
        self.app.requests.clear();
        self.presses(Key::Enter);
        for _ in 0..500 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            self.wait(0.02);
            let shown = self.app.requests.iter().find_map(|r| match r {
                Request::Show(path) => Some(path.clone()),
                _ => None,
            });
            if shown.is_some() {
                return shown;
            }
        }
        None
    }
}

fn pages(file: &Path) -> usize {
    let bytes = std::fs::read(file).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    let word = b"/Type /Page ";
    let tight = b"/Type/Page/";
    bytes.windows(word.len()).filter(|w| *w == word || w.starts_with(tight)).count()
}

#[test]
fn a_schematic_is_printed_with_all_its_sheets() {
    let (mut p, dir) = Person::with_schematic("print");
    let file = p.prints().expect("it is shown");
    assert_eq!(file, dir.join("test schematic.pdf"));
    assert_eq!(pages(&file), p.doc().pages.as_ref().unwrap().design.sheets.len());
    assert!(!p.app.is_unsaved());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_board_is_printed_layer_by_layer() {
    let dir = std::env::temp_dir().join(format!("ecad-print-board-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.kicad_pcb");
    std::fs::write(&path, board()).unwrap();
    let mut p = Person::at(Document::open(&path).unwrap());
    let file = p.prints().expect("it is shown");
    assert_eq!(file, dir.join("a board.pdf"));
    assert!(pages(&file) > 1);
    std::fs::remove_dir_all(dir).unwrap();
}
