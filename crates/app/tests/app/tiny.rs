//! Windows of any size: a desktop may make them smaller than was asked, also for a moment only.

use crate::person::Person;
use crate::project::board;
use ecad_app::app::Command;
use ecad_app::document::Document;
use ecad_app::input::{Button, Event, Key};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

const SIZES: [[u32; 2]; 9] = [
    [1200, 800],
    [720, 480],
    [400, 300],
    [300, 900],
    [1200, 60],
    [274, 100],
    [120, 700],
    [20, 20],
    [1, 1],
];

/// Resizes to every size, with the panels and without, and says where that went wrong.
pub fn squeeze(p: &mut Person, what: &str, wrong: &mut Vec<String>) {
    for size in SIZES {
        for panels in [true, false] {
            let fine = catch_unwind(AssertUnwindSafe(|| {
                p.app.panels = panels;
                p.does(Event::Resize(size));
                // The pointer rests in the middle, so what is under it is lit.
                p.does(Event::Pointer(size.map(|s| f64::from(s) / 2.0)));
                p.wait(0.03);
            }));
            if fine.is_err() {
                wrong.push(format!("{what} at {size:?}, panels {panels}"));
            }
        }
    }
    p.app.panels = true;
    p.does(Event::Resize(SIZES[0]));
}

/// Runs every command with something selected, and squeezes what it shows.
fn squeeze_all(start: impl Fn() -> Person) {
    let mut wrong = Vec::new();
    squeeze(&mut start(), "nothing", &mut wrong);
    for command in Command::ALL {
        let mut p = start();
        p.app.run(*command);
        p.wait(0.05);
        squeeze(&mut p, command.name(), &mut wrong);
        // Something typed shows other things.
        p.types("r");
        p.wait(0.05);
        squeeze(&mut p, &format!("{} with a letter", command.name()), &mut wrong);
        p.presses(Key::Escape);
    }
    assert!(wrong.is_empty(), "{} mistakes:\n{}", wrong.len(), wrong.join("\n"));
}

/// A board on its own, in a folder of its own.
fn board_file(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ecad-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tiny.kicad_pcb");
    std::fs::write(&file, board()).unwrap();
    file
}

fn at_board(file: &Path) -> Person {
    let mut p = Person::at(Document::open(file).unwrap());
    p.clicks(20.0, 20.0);
    assert!(!p.doc().selection.is_empty());
    p
}

#[test]
fn a_board_fits_any_window() {
    let file = board_file("tiny-board");
    squeeze_all(|| at_board(&file));
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
fn a_schematic_fits_any_window() {
    let (_, dir) = Person::with_schematic("tiny-pages");
    squeeze_all(|| {
        let mut p = Person::at(Document::open(&dir.join("test.kicad_sch")).unwrap());
        p.clicks(50.8, 50.8);
        assert!(!p.doc().selection.is_empty());
        p
    });
    std::fs::remove_dir_all(dir).unwrap();
}

/// The button is in the bar, so the panels come while the bar is drawn. That ended the app.
#[test]
fn panels_come_back_by_their_button() {
    let file = board_file("tiny-button");
    let mut p = at_board(&file);
    let size = SIZES[0].map(f64::from);
    for shown in [false, true] {
        p.does(Event::Pointer([size[0] - 20.0, 20.0]));
        p.does(Event::Press(Button::Left));
        p.does(Event::Release(Button::Left));
        p.wait(0.02);
        assert_eq!(p.app.panels, shown);
    }
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

/// Clicks, keys and sizes without any sense, always the same ones.
#[test]
fn nothing_that_is_pressed_ends_the_app() {
    let mut wrong = Vec::new();
    for seed in 1..=40u64 {
        // New projects are made beside the folder of this one, so that has a folder around it.
        let (_, from) = Person::with_schematic(&format!("tiny-any-{seed}"));
        let around = from.with_extension("around");
        let dir = around.join("design");
        std::fs::create_dir_all(&around).unwrap();
        std::fs::rename(from, &dir).unwrap();
        let file = dir.join("test.kicad_pcb");
        std::fs::write(&file, board()).unwrap();
        let mut p = Person::at(Document::open(&dir.join("test.kicad_sch")).unwrap());
        p.app.meet(Document::open(&file).unwrap());
        if seed % 2 == 0 {
            p.app.run(Command::Switch);
        }
        let mut state = seed;
        let mut any = |n: u64| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) % n
        };
        let mut size = SIZES[0];
        for step in 0..250 {
            let command = Command::ALL[any(Command::ALL.len() as u64) as usize];
            let place = size.map(|s| any(u64::from(s)) as f64);
            let what = any(20);
            let fine = catch_unwind(AssertUnwindSafe(|| match what {
                0..11 => {
                    p.does(Event::Pointer(place));
                    p.does(Event::Press(Button::Left));
                    p.does(Event::Release(Button::Left));
                }
                11 => {
                    size = SIZES[(place[0] + place[1]) as usize % SIZES.len()];
                    p.does(Event::Resize(size));
                }
                12 => p.does(Event::Wheel(place[0] % 7.0 - 3.0)),
                13 | 14 => p.presses(Key::Escape),
                15 => p.presses(Key::Enter),
                16 => p.types("r1"),
                // Windows inside the window keep commands away.
                _ if p.app.in_window() => {}
                _ => p.app.run(command),
            }));
            if fine.is_err() || catch_unwind(AssertUnwindSafe(|| p.wait(0.02))).is_err() {
                wrong.push(format!(
                    "seed {seed}, step {step}: {what} {} {place:?} {size:?}",
                    command.name()
                ));
                break;
            }
        }
        // Work in the background, such as files for the factory, may still write there for a moment.
        drop(p);
        let mut tries = 0;
        while let Err(e) = std::fs::remove_dir_all(&around) {
            tries += 1;
            assert!(tries < 500, "{around:?} is still written to: {e}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    assert!(wrong.is_empty(), "{} mistakes:\n{}", wrong.len(), wrong.join("\n"));
}

/// Files are read in the background, so one may come up while somebody searches in another.
#[test]
fn the_search_keeps_up_with_what_is_shown() {
    let file = board_file("tiny-search");
    let mut p = at_board(&file);
    p.app.run(Command::Search);
    p.types("R1");
    p.wait(0.02);
    let nothing = ecad_board::Board::parse("(kicad_pcb (version 20241229))".to_owned()).unwrap();
    p.app.show(Document::new(file.with_file_name("empty.kicad_pcb"), nothing), false);
    p.wait(0.02);
    p.presses(Key::Enter);
    p.wait(0.02);
    assert!(p.doc().selection.is_empty());
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
fn the_start_screen_fits_any_window() {
    let mut wrong = Vec::new();
    let file = board_file("tiny-start");
    for command in [
        None,
        Some(Command::New),
        Some(Command::Search),
        Some(Command::Preferences),
        Some(Command::About),
    ] {
        let mut p = at_board(&file);
        p.app.run(Command::Start);
        p.wait(0.1);
        if let Some(command) = command {
            p.app.run(command);
        }
        squeeze(&mut p, command.map_or("start", Command::name), &mut wrong);
    }
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    assert!(wrong.is_empty(), "{} mistakes:\n{}", wrong.len(), wrong.join("\n"));
}
