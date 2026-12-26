//! Themes: choosing one, and colour files of KiCad.

use crate::person::Person;
use ecad_app::app::{Command, Request};
use ecad_app::colors::{Paints, Places};
use ecad_app::document::Document;
use ecad_app::input::{Event, Key};
use ecad_app::prefs::Prefs;
use ecad_app::theme::{self, Shade};
use ecad_app::update::BLANK;
use ecad_board::Board;
use std::path::PathBuf;

const PURPLE: &str = r##"{"meta": {"name": "Purple"}, "board": {"background": "#200020"}}"##;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let at = std::env::temp_dir().join(format!("ecad-colors-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(at.join("kicad")).unwrap();
        Folder(at)
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let at = self.0.join(name);
        std::fs::write(&at, text).unwrap();
        at
    }

    fn own(&self) -> PathBuf {
        self.0.join("own")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn person(folder: &Folder) -> Person {
    let mut p = Person::at(Document::new("board.kicad_pcb".into(), Board::parse(BLANK).unwrap()));
    p.app.color_places = Places { own: Some(folder.own()), others: vec![folder.0.join("kicad")] };
    p
}

/// Steps with Tab until the choice is another one.
fn tabs_until(p: &mut Person, is_there: impl Fn(&Prefs) -> bool) -> bool {
    for n in 1..12 {
        p.app.set_prefs(Prefs::default());
        p.app.run(Command::Colors);
        p.wait(0.3);
        (0..n).for_each(|_| p.presses(Key::Tab));
        p.presses(Key::Enter);
        p.wait(0.1);
        if is_there(&p.app.prefs) {
            return true;
        }
        p.presses(Key::Escape);
    }
    false
}

#[test]
fn a_theme_is_chosen_with_keys_seen_at_once_and_given_back() {
    let folder = Folder::new("keys");
    let mut p = person(&folder);
    let dark = theme::look().board;
    assert!(tabs_until(&mut p, |f| f.shade == Shade::Light));
    // The page is still open, and everything has its colours already.
    let light = theme::look();
    assert_eq!(light.name, "Light");
    assert_ne!(light.board, dark);
    assert!(p.app.requests.contains(&Request::Prefs));
    p.presses(Key::Escape);
    p.wait(0.1);
    assert_eq!((p.app.prefs.shade, theme::look().board), (Shade::Dark, dark));

    assert!(tabs_until(&mut p, |f| f.paints == Paints::KiCad));
    assert_eq!((theme::look().name.as_str(), p.app.prefs.shade), ("KiCad", Shade::Dark));
}

#[test]
fn files_of_kicad_are_found_by_themselves() {
    let folder = Folder::new("found");
    let file = folder.file("kicad/purple.json", PURPLE);
    folder.file("kicad/broken.json", "{");
    let mut p = person(&folder);
    assert!(tabs_until(&mut p, |f| f.paints == Paints::File(file.clone())));
    assert_eq!(theme::look().name, "Purple");
    // It stays through the file of the preferences.
    let kept = Prefs::read(&p.app.prefs.write());
    assert_eq!(kept, p.app.prefs);
}

#[test]
fn an_opened_file_is_kept_and_a_broken_one_changes_nothing() {
    let folder = Folder::new("opened");
    let file = folder.file("purple.json", PURPLE);
    let mut p = person(&folder);
    p.does(Event::File(file.clone()));
    p.wait(0.1);
    let copy = folder.own().join("purple.json");
    assert_eq!(p.app.prefs.paints, Paints::File(copy.clone()));
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), PURPLE);
    // The board stays open, and the download can go.
    assert!(p.app.doc.is_some());
    std::fs::remove_file(&file).unwrap();
    p.app.set_prefs(p.app.prefs.clone());
    assert_eq!(theme::look().name, "Purple");

    // With the page open, any such file is meant to be colours.
    let before = p.app.prefs.clone();
    for (name, text) in [("no.json", "{"), ("other.json", r#"{"hello": 1}"#)] {
        p.does(Event::File(folder.file(name, text)));
        p.wait(0.1);
        assert_eq!(p.app.prefs, before, "{name}");
        assert!(p.app.notice.as_ref().is_some_and(|n| n.error), "{name}");
    }
    assert!(!folder.own().join("no.json").exists());

    // One that is gone later is no reason to stop: the usual colours come back.
    std::fs::remove_file(&copy).unwrap();
    p.app.set_prefs(before);
    p.wait(0.1);
    assert_eq!(theme::look().name, "Dark");
}

/// Two windows of one program never get each other's colours.
#[test]
fn each_window_has_its_own() {
    let folder = Folder::new("two");
    let (mut a, mut b) = (person(&folder), person(&folder));
    a.app.set_prefs(Prefs { shade: Shade::Light, ..Prefs::default() });
    b.wait(0.02);
    assert_eq!(theme::look().name, "Dark");
    a.wait(0.02);
    assert_eq!(theme::look().name, "Light");
}
