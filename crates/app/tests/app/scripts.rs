//! Writing and running scripts.

use crate::person::Person;
use ecad_app::app::{Command, Request};
use ecad_app::input::{Button, Event, Key, Mods};
use std::time::Duration;

impl Person {
    fn holds(&mut self, mods: Mods, key: Key) {
        self.does(Event::Mods(mods));
        self.presses(key);
        self.does(Event::Mods(Mods::default()));
    }

    /// Replaces the script that is there, and runs it to its end.
    fn runs(&mut self, script: &str) -> &str {
        self.command('a');
        self.does(Event::Paste(script.to_owned()));
        self.wait(0.02);
        self.holds(Mods { command: true, ..Mods::default() }, Key::Enter);
        self.comes_to_an_end();
        &self.app.scripts.answer().expect("the script has ended").text
    }

    fn comes_to_an_end(&mut self) {
        while self.app.scripts.is_running() {
            std::thread::sleep(Duration::from_millis(1));
            self.wait(0.01);
        }
    }

    fn x_of(&self, reference: &str) -> i32 {
        let parts = &self.doc().board.footprints;
        let part = parts.iter().find(|f| f.reference() == reference);
        part.expect("the part is there").transform.translate.x
    }
}

#[test]
fn a_script_moves_what_is_selected_and_can_be_taken_back() {
    let mut p = Person::new();
    p.clicks(8.0, 10.0);
    assert!(p.has()[0].contains("R1"), "{:?}", p.has());
    let selected = p.has();
    p.presses(Key::F(9));
    let said = p.runs("# Step aside\nfor q in selected: print(q.ref)");
    assert!(!said.is_empty());
    p.runs("# Step aside\npart(\"R1\").move(1,0)");
    let answer = p.app.scripts.answer().unwrap();
    assert!(answer.ok && answer.changed, "{}", answer.text);
    assert_eq!((p.x_of("R1"), p.has()), (11_000_000, selected));
    p.command('z');
    assert_eq!(p.x_of("R1"), 10_000_000);
    p.command('y');
    assert_eq!(p.x_of("R1"), 11_000_000);
    assert!(p.app.is_unsaved());
}

#[test]
fn a_mistake_changes_nothing() {
    let mut p = Person::new();
    p.presses(Key::F(9));
    let said = p.runs("part(\"R1\").move(1,0)\npart(\"R9\").move(1,0)");
    assert!(said.starts_with("line 2: "), "{said}");
    assert_eq!(p.x_of("R1"), 10_000_000);
    assert!(!p.doc().can_undo());
    // One that never ends on its own ends as well.
    let said = p.runs("def f(n):\n    return f(n+1)\nprint(f(1))");
    assert!(said.starts_with("line "), "{said}");
}

#[test]
fn what_changes_meanwhile_is_kept() {
    let mut p = Person::new();
    p.presses(Key::F(9));
    p.does(Event::Paste("part(\"R1\").move(1,0)".to_owned()));
    p.does(Event::Mods(Mods { command: true, ..Mods::default() }));
    p.presses(Key::Enter);
    assert!(p.app.scripts.is_running());
    // Before the app looks for an answer again.
    let doc = p.app.doc.as_mut().unwrap();
    let r2 = doc.board.footprints[1].node;
    doc.change("Lock", |e| e.set_locked(r2, true).map(|()| None)).unwrap();
    p.does(Event::Mods(Mods::default()));
    p.comes_to_an_end();
    let answer = p.app.scripts.answer().unwrap();
    assert!(!answer.ok && answer.text.contains("changed while"), "{}", answer.text);
    assert_eq!(p.x_of("R1"), 10_000_000);
    assert!(p.doc().board.footprints[1].locked);
}

#[test]
fn letters_are_for_the_script_until_one_clicks_elsewhere() {
    let mut p = Person::new();
    p.presses(Key::F(9));
    assert!(p.app.scripts.is_open());
    p.types("for p in parts():");
    p.presses(Key::Enter);
    p.types("print(p)");
    p.presses(Key::Enter);
    p.presses(Key::Letter('h'));
    p.types("h");
    p.wait(0.02);
    assert_eq!(p.app.scripts.text(), "for p in parts():\n    print(p)\n    h");
    assert!(p.app.panels);
    p.command('a');
    p.command('c');
    let is_copied = |r: &Request| matches!(r, Request::Copy(t) if t.starts_with("for p"));
    assert!(p.app.requests.iter().any(is_copied));

    // On the board, letters are commands again, and the panel stays.
    p.points(20.0, 1.0);
    p.does(Event::Press(Button::Left));
    p.does(Event::Release(Button::Left));
    p.presses(Key::Letter('h'));
    assert!(!p.app.panels && p.app.scripts.is_open());
    p.presses(Key::F(9));
    p.types("x");
    p.wait(0.02);
    assert_eq!(p.app.scripts.text(), "x");
    p.presses(Key::Escape);
    assert!(!p.app.scripts.is_open());
    p.presses(Key::F(9));
    assert_eq!(p.app.scripts.text(), "x");
}

#[test]
fn a_script_works_on_several_sheets() {
    let (mut p, dir) = Person::with_schematic("scripts");
    p.app.run(Command::Script);
    let said =
        p.runs("# Other values\nfor q in parts(\"R*\"): q.value(\"1k\")\nprint(len(parts()))");
    assert!(said.starts_with("3\n"), "{said}");
    let values = |p: &Person| -> Vec<String> {
        let design = &p.doc().pages.as_ref().unwrap().design;
        design.parts.iter().map(|q| q.value.clone()).collect()
    };
    assert_eq!(values(&p), ["1k"; 3]);
    p.command('s');
    p.wait(0.1);
    for file in ["test.kicad_sch", "power.kicad_sch"] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        assert!(text.contains("\"1k\"") && !text.contains("\"10k\""), "{file}");
    }
    p.command('z');
    assert_eq!(values(&p), ["10k"; 3]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_script_is_kept_saved_and_opened_again() {
    let dir = std::env::temp_dir().join(format!("ecad-keep-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (store, file) = (dir.join("scripts.json"), dir.join("blink"));
    let mut p = Person::new();
    p.app.scripts.load(store.clone());
    p.presses(Key::F(9));
    p.does(Event::Paste("# Blink\nif True:\n\tprint(1)".to_owned()));
    p.wait(1.2);
    assert!(p.app.requests.contains(&Request::KeepScripts));
    p.app.scripts.keep();

    // As if the app had been closed.
    let mut p = Person::new();
    p.app.scripts.load(store.clone());
    p.presses(Key::F(9));
    assert_eq!(p.app.scripts.text(), "# Blink\nif True:\n    print(1)");
    assert_eq!(p.app.scripts.name(), ("Script", true));
    p.does(Event::SaveScript(file.clone()));
    assert_eq!(p.app.scripts.name(), ("blink", false));
    let file = file.with_extension("kern");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), p.app.scripts.text());

    // What another program changes is run, and what is typed is not lost to another file.
    std::fs::write(&file, "print(2)").unwrap();
    p.holds(Mods { command: true, ..Mods::default() }, Key::Enter);
    p.comes_to_an_end();
    assert_eq!(p.app.scripts.answer().unwrap().text, "2\n");
    p.types("x");
    p.wait(0.02);
    assert_eq!(p.app.scripts.name(), ("blink", true));
    p.does(Event::File(file.clone()));
    assert_eq!(p.app.scripts.text(), "print(2)");
    p.app.scripts.keep();
    let kept = std::fs::read_to_string(&store).unwrap();
    assert!(kept.contains("xprint(2)") || kept.contains("print(2)x"), "{kept}");
    std::fs::remove_dir_all(dir).unwrap();
}
