//! Copy, cut and paste, also from one window to another.

use crate::person::Person;
use crate::project::board;
use ecad_app::app::Request;
use ecad_app::document::{Document, Target};
use ecad_app::input::{Button, Event, Key};
use ecad_sexpr::Style;

fn on_board(name: &str) -> Person {
    let dir = std::env::temp_dir().join(format!("ecad-app-clip-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.kicad_pcb");
    std::fs::write(&path, board()).unwrap();
    Person::at(Document::open(&path).unwrap())
}

impl Person {
    /// What the window would put on the clipboard now.
    fn clipboard(&mut self) -> String {
        let mut copied = self.app.requests.drain(..).filter_map(|r| match r {
            Request::Copy(text) => Some(text),
            _ => None,
        });
        copied.next_back().expect("something was copied")
    }

    /// Presses Ctrl V with this on the clipboard.
    fn pastes(&mut self, text: &str) {
        self.app.requests.clear();
        self.command('v');
        assert!(self.app.requests.contains(&Request::Paste));
        self.does(Event::Paste(text.to_owned()));
        self.wait(0.5);
    }

    pub fn file(&self) -> String {
        match &self.doc().pages {
            Some(p) => p.page().doc.write(Style::Normal),
            None => self.doc().board.doc.write(Style::Normal),
        }
    }

    fn part_names(&self) -> Vec<String> {
        let mut all: Vec<String> = match &self.doc().pages {
            Some(p) => p.design.parts.iter().map(|p| p.reference.clone()).collect(),
            None => self.doc().board.footprints.iter().map(|f| f.reference().to_owned()).collect(),
        };
        all.sort();
        all
    }

    fn picks_first_part(&mut self) {
        self.clicks(200.0, 150.0);
        self.clicks(50.8, 50.8);
    }
}

#[test]
fn a_part_goes_from_one_board_to_another() {
    let (mut a, mut b) = (on_board("from"), on_board("to"));
    a.clicks(20.0, 20.0);
    a.command('c');
    let text = a.clipboard();
    let before = b.file();
    b.points(50.0, 30.0);
    b.pastes(&text);
    assert_eq!(b.doc().board.footprints.len(), 4);
    let new = b.doc().board.footprints.last().unwrap();
    let at = new.transform.translate;
    assert!(
        (at.x - 50_000_000).abs() < 1_500_000 && (at.y - 30_000_000).abs() < 1_500_000,
        "{at:?}"
    );
    assert_eq!(b.has().len(), 1, "the new part is selected");
    b.command('z');
    assert_eq!(b.file(), before, "one step takes it back");
}

#[test]
fn copies_never_lie_on_each_other() {
    let mut p = on_board("beside");
    p.clicks(20.0, 20.0);
    p.command('c');
    let text = p.clipboard();
    for _ in 0..3 {
        p.pastes(&text);
    }
    let doc = p.doc();
    let new: Vec<_> = [0, 3, 4, 5].iter().map(|&i| doc.bounds_of(&[Target::Part(i)])).collect();
    for (i, a) in new.iter().enumerate() {
        assert!(new[i + 1..].iter().all(|b| !a.touches(b)), "{new:?}");
    }
}

#[test]
fn cutting_takes_it_away() {
    let mut p = on_board("cut");
    p.clicks(20.0, 20.0);
    p.command('x');
    let text = p.clipboard();
    assert_eq!(p.doc().board.footprints.len(), 2);
    p.points(20.0, 30.0);
    p.pastes(&text);
    assert_eq!(p.part_names(), ["R1", "R2", "R3"]);
}

#[test]
fn symbols_keep_their_names_where_they_are_free() {
    let (mut a, _) = Person::with_schematic("clip-from");
    let before = a.part_names();
    a.picks_first_part();
    a.command('c');
    let text = a.clipboard();
    let file = a.file();
    a.pastes(&text);
    let now = a.part_names();
    assert_eq!(now.len(), before.len() + 1);
    let mut once = now.clone();
    once.dedup();
    assert_eq!(now, once, "every part has a name of its own");
    a.command('z');
    assert_eq!(a.file(), file);

    // Taken out here, it comes back with the name it had.
    a.picks_first_part();
    a.command('x');
    let text = a.clipboard();
    assert_eq!(a.part_names().len(), before.len() - 1);
    a.pastes(&text);
    assert_eq!(a.part_names(), before);
}

#[test]
fn what_does_not_fit_is_said() {
    let mut b = on_board("wrong");
    let (mut s, _) = Person::with_schematic("clip-wrong");
    s.picks_first_part();
    s.command('c');
    let text = s.clipboard();
    let before = b.file();
    for text in [text.as_str(), "some words", "", "(kicad_pcb", "(symbol)"] {
        b.app.notice = None;
        b.pastes(text);
        assert_eq!(b.file(), before);
        assert!(b.app.notice.is_some(), "{text}");
    }
    b.command('c');
    assert!(!b.app.requests.iter().any(|r| matches!(r, Request::Copy(_))));
}

#[test]
fn text_fields_have_a_clipboard_of_their_own() {
    let mut p = on_board("field");
    p.command('k');
    p.does(Event::Paste("(kicad_pcb".to_owned()));
    assert_eq!(p.doc().board.footprints.len(), 3);
    p.presses(Key::Escape);
    p.does(Event::Press(Button::Left));
    p.does(Event::Release(Button::Left));
}

#[test]
fn wires_and_parts_go_to_another_schematic_joined_as_they_were() {
    let (mut a, _) = Person::with_schematic("clip-wires");
    // From the right, so what it only touches is taken as well.
    a.drags([92.0, 60.0], [40.0, 40.0]);
    assert!(a.has().len() > 3, "{:?}", a.has());
    a.command('c');
    let text = a.clipboard();
    let (mut b, _) = Person::with_schematic("clip-wires-to");
    b.points(100.0, 120.0);
    b.pastes(&text);
    assert_eq!(b.part_names(), ["R1", "R2", "R3", "R4", "R5"]);
    let design = &b.doc().pages.as_ref().unwrap().design;
    let nets = ecad_schematic::Nets::new(design);
    let joined = nets.all.iter().any(|n| {
        let has = |r: &str| n.nodes.iter().any(|n| n.reference == r);
        has("R4") && has("R5")
    });
    assert!(joined, "the wire between them came along");
}
