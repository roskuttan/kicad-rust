//! Files for the board house.

use crate::person::Person;
use ecad_app::app::{Command, Request};
use ecad_app::document::Document;
use ecad_app::input::Key;
use ecad_board::Board;
use ecad_guide::{Stage, State};
use std::path::{Path, PathBuf};
use std::time::Duration;

impl Person {
    /// Opens the page and gives what looks unfinished.
    pub fn asks_for_files(&mut self) -> Vec<String> {
        self.app.run(Command::Make);
        while self.app.doubts().is_none() {
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
        self.app.doubts().unwrap().iter().map(|d| d.text.clone()).collect()
    }
}

/// Two pads that are joined by a track, with an area of copper over all of it on the back.
fn board(edge: &str, track: &str, fill: &str) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test") (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (1 "F.Mask" user) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "VCC") (net 2 "GND")
  (footprint "Lib:Pin" (layer "F.Cu") (uuid "a") (at 10 10) (attr through_hole)
    (property "Reference" "J1" (at 0 -3) (layer "F.SilkS") (effects (font (size 1 1))))
    (property "Value" "Pin" (at 0 3) (layer "F.SilkS") (effects (font (size 1 1))))
    (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu") (net 1 "VCC")))
  (footprint "Lib:Pin" (layer "F.Cu") (uuid "b") (at 30 10) (attr through_hole)
    (property "Reference" "J2" (at 0 -3) (layer "F.SilkS") (effects (font (size 1 1))))
    (property "Value" "Pin" (at 0 3) (layer "F.SilkS") (effects (font (size 1 1))))
    (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu") (net 1 "VCC")))
  {edge} {track}
  (zone (net 2) (net_name "GND") (layer "B.Cu") (uuid "c") (hatch edge 0.5) (min_thickness 0.25)
    (polygon (pts (xy 1 1) (xy 39 1) (xy 39 19) (xy 1 19))) {fill})
)"#
    );
    Board::parse(&text).unwrap()
}

const EDGE: &str = r#"(gr_rect (start 0 0) (end 40 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts") (uuid "d"))"#;
const TRACK: &str =
    r#"(segment (start 10 10) (end 30 10) (width 0.5) (layer "F.Cu") (net 1) (uuid "e"))"#;

fn fill(right: f64) -> String {
    format!(
        r#"(filled_polygon (layer "B.Cu") (pts (xy 12 2) (xy {right} 2) (xy {right} 18) (xy 12 18)))"#
    )
}

fn at(path: PathBuf, board: Board) -> Person {
    Person::at(Document::new(path, board))
}

#[test]
fn a_finished_board_is_written_as_three_files() {
    let folder = std::env::temp_dir().join(format!("ecad-make-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut p = at(folder.join("two pins.kicad_pcb"), board(EDGE, TRACK, &fill(28.0)));
    assert_eq!(p.asks_for_files(), [""; 0]);
    // Nothing is missing and nothing is there that could be lost, so there is no question.
    while !p.app.has_made_files() {
        std::thread::sleep(Duration::from_millis(1));
        p.wait(0.01);
    }
    let made = folder.join("fabrication");
    let read = |name: &str| std::fs::read(made.join(name)).unwrap();
    let archive = read("two pins-gerber.zip");
    assert_eq!(archive[..4], *b"PK\x03\x04");
    let holds = |name: &[u8]| archive.windows(name.len()).any(|w| w == name);
    assert!(holds(b"two pins-F_Cu.gtl") && holds(b"two pins-Edge_Cuts.gm1"));
    assert!(holds(b"two pins.drl"));
    let list = String::from_utf8(read("two pins-parts.csv")).unwrap();
    assert!(list.contains("\"J1,J2\",\"Pin\",\"Pin\",\"2\""), "{list}");
    assert_eq!(String::from_utf8(read("two pins-all-pos.csv")).unwrap().lines().count(), 3);

    // The page is still there, and closes with Enter.
    p.presses(Key::Enter);
    assert!(p.app.doubts().is_none());
    assert!(!p.app.requests.iter().any(|r| matches!(r, Request::Show(_))));
    // The path ends here.
    let state = |p: &Person| p.app.guide.path().unwrap().step(Stage::Make).state;
    p.waits_for_the_path();
    assert_eq!(state(&p), State::Done);
    // After a change they are old.
    p.clicks(10.0, 10.0);
    p.presses(Key::Delete);
    assert!(!p.app.has_made_files());
    p.waits_for_the_path();
    assert_ne!(state(&p), State::Done);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn says_what_is_not_finished() {
    let mut p = at("a.kicad_pcb".into(), board("", "", ""));
    let all = [
        "The board has no outline yet",
        "1 connection is missing",
        "1 copper area is not filled, so that copper will be missing",
    ];
    assert_eq!(p.asks_for_files(), all);
    // Enter alone does not make such a board.
    p.presses(Key::Enter);
    p.wait(0.1);
    assert!(p.app.doubts().is_some());
    p.presses(Key::Escape);
    assert!(p.app.doubts().is_none());

    let open = r#"(gr_line (start 0 0) (end 40 0) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts") (uuid "d"))"#;
    let mut p = at("a.kicad_pcb".into(), board(open, TRACK, &fill(35.0)));
    let all = ["The board's outline is not closed", "Copper areas touch another net in 1 place"];
    assert_eq!(p.asks_for_files(), all);
}

/// `ECAD_BOARDS` names a list of boards.
#[test]
#[ignore = "needs a list of boards"]
fn doubts_about_real_boards() {
    let list = std::env::var("ECAD_BOARDS").expect("ECAD_BOARDS is set");
    for path in std::fs::read_to_string(list).unwrap().lines() {
        let Ok(board) = Board::open(Path::new(path)) else { continue };
        let mut p = at(path.into(), board);
        let start = std::time::Instant::now();
        let found = p.asks_for_files();
        println!("{:6.0} ms {path}: {found:?}", start.elapsed().as_secs_f64() * 1e3);
    }
}

#[test]
fn areas_can_be_filled_from_the_page() {
    let folder = std::env::temp_dir().join(format!("ecad-make-areas-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("fabrication")).unwrap();
    let mut p = at(folder.join("a.kicad_pcb"), board(EDGE, TRACK, &fill(35.0)));
    assert_eq!(p.asks_for_files(), ["Copper areas touch another net in 1 place"]);
    assert_eq!(p.app.doubts().unwrap()[0].about, ecad_finish::About::Copper);
    p.presses(Key::Escape);
    p.presses(Key::Letter('b'));
    // The page waits for the copper.
    assert_eq!(p.asks_for_files(), [""; 0]);
    p.presses(Key::Escape);
    // One undo, and the old copper is back.
    p.app.run(Command::Undo);
    assert_eq!(p.asks_for_files(), ["Copper areas touch another net in 1 place"]);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn files_are_made_anew_without_a_question_unless_someone_changed_them() {
    let folder = std::env::temp_dir().join(format!("ecad-make-again-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut p = at(folder.join("a.kicad_pcb"), board(EDGE, TRACK, &fill(28.0)));
    let made = folder.join("fabrication");
    let list = made.join("a-parts.csv");
    let place = made.join("a-all-pos.csv");
    for _ in 0..2 {
        assert_eq!(p.asks_for_files(), [""; 0]);
        while p.app.is_writing_files() || !place.exists() {
            std::thread::sleep(Duration::from_millis(1));
            p.wait(0.01);
        }
        p.presses(Key::Enter);
        std::fs::remove_file(&place).unwrap();
    }
    // Someone has added to the list of parts since.
    let later = std::time::SystemTime::now() + Duration::from_secs(60);
    let file = std::fs::OpenOptions::new().append(true).open(&list).unwrap();
    file.set_modified(later).unwrap();
    p.asks_for_files();
    p.wait(0.3);
    assert!(!place.exists());
    p.presses(Key::Enter);
    while !place.exists() {
        std::thread::sleep(Duration::from_millis(1));
        p.wait(0.01);
    }
    std::fs::remove_dir_all(&folder).unwrap();
}
