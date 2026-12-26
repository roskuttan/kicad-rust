//! Only looking at a design.

use crate::person::Person;
use crate::project::board;
use ecad_app::app::{Command, Request};
use ecad_app::document::Document;
use ecad_app::input::{Event, Key, Mods};
use ecad_sexpr::Style;

fn text(p: &Person) -> String {
    match &p.doc().pages {
        Some(s) => s.design.pages.iter().map(|p| p.1.doc.write(Style::Normal)).collect(),
        None => p.doc().board.doc.write(Style::Normal),
    }
}

fn on_board() -> Person {
    let board = ecad_board::Board::parse(board()).unwrap();
    // Printing writes next to the board.
    let dir = std::env::temp_dir().join(format!("ecad-look-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Person::at(Document::new(dir.join("look.kicad_pcb"), board))
}

#[test]
fn nothing_changes_whatever_one_does() {
    let (schematic, _) = Person::with_schematic("looking");
    for (mut p, x, y) in [(on_board(), 20.0, 20.0), (schematic, 50.8, 50.8)] {
        p.command('l');
        assert!(p.app.looks_only());
        let before = text(&p);
        let after = |p: &mut Person, what: &str| {
            p.wait(0.3);
            assert_eq!(text(p), before, "{what}");
            assert!(!p.app.is_unsaved(), "{what}");
        };
        for &command in Command::ALL {
            p.clicks(x, y);
            p.app.run(command);
            p.points(x + 5.0, y + 5.0);
            p.clicks(x + 10.0, y + 5.0);
            if command == Command::New {
                // Enter would go on with a board of its own.
                p.presses(Key::Escape);
            }
            p.presses(Key::Enter);
            p.presses(Key::Escape);
            p.presses(Key::Escape);
            if !p.app.looks_only() {
                assert_eq!(command, Command::Look);
                p.app.run(Command::Look);
            }
            if p.app.is_at_start() {
                p.presses(Key::Escape);
            }
            after(&mut p, command.name());
        }
        p.clicks(x, y);
        for key in [Key::Left, Key::Delete, Key::Letter('r'), Key::Letter('e')] {
            p.presses(key);
            after(&mut p, &format!("{key:?}"));
        }
        p.drags([x, y], [x + 10.0, y]);
        after(&mut p, "a drag");
        p.does(Event::Paste(before.clone()));
        after(&mut p, "pasting");
    }
}

#[test]
fn changes_can_be_allowed_again_and_copies_be_taken() {
    let mut p = on_board();
    p.command('l');
    p.clicks(20.0, 20.0);
    assert_eq!(p.has(), ["Part on the front  R1"]);
    p.command('c');
    assert!(p.app.requests.iter().any(|r| matches!(r, Request::Copy(_))));
    p.presses(Key::Letter('r'));
    let said = &p.app.notice.as_ref().unwrap().text;
    assert_eq!(said, "You are only looking. Ctrl L allows changes");
    p.command('l');
    p.does(Event::Mods(Mods::default()));
    p.presses(Key::Letter('r'));
    assert!(p.app.is_unsaved());
}
