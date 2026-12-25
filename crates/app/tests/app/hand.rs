//! Pointing and drawing with keys only.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::input::{Event, Key, Mods};
use ecad_geom::pt;

impl Person {
    fn jumps(&mut self, key: Key) {
        self.does(Event::Mods(Mods { command: true, ..Mods::default() }));
        self.presses(key);
        self.does(Event::Mods(Mods::default()));
    }

    fn lines_drawn(&self) -> usize {
        self.doc().pages.as_ref().unwrap().page().lines.len()
    }
}

#[test]
fn a_wire_is_drawn_without_a_mouse() {
    let (mut p, _) = Person::with_schematic("hand");
    p.app.run(Command::NextSheet);
    p.wait(1.0);
    p.points(50.8, 101.6);
    p.does(Event::PointerLeft);
    // From wherever it is, to the end of a pin of R3.
    p.app.hand = Some(pt(50_800_000, 101_600_000));
    p.jumps(Key::Right);
    assert_eq!(p.app.hand, Some(pt(55_880_000, 101_600_000)));
    let before = p.lines_drawn();
    p.presses(Key::Letter('w'));
    for key in [Key::Right, Key::Right, Key::Right, Key::Down, Key::Down] {
        p.presses(key);
    }
    assert_eq!(p.app.hand, Some(pt(59_690_000, 104_140_000)));
    // Once for the corner, and there again for the end.
    p.presses(Key::Enter);
    assert_eq!(p.lines_drawn(), before);
    p.presses(Key::Enter);
    assert_eq!(p.lines_drawn(), before + 2);
    p.command('z');
    assert_eq!(p.lines_drawn(), before);

    // A mouse that moves takes over.
    p.points(20.0, 20.0);
    assert_eq!(p.app.hand, None);

    // One that rests on a panel is not in the way.
    p.does(Event::Pointer([20.0, 90.0]));
    p.presses(Key::Escape);
    p.presses(Key::Right);
    assert!(p.app.hand.is_some());
}

#[test]
fn arrows_move_what_is_selected() {
    let (mut p, _) = Person::with_schematic("nudge");
    p.clicks(50.8, 50.8);
    assert_eq!(p.has().len(), 1);
    let at = |p: &Person| {
        let page = p.doc().pages.as_ref().unwrap().page();
        page.symbols.iter().map(|s| s.at).collect::<Vec<_>>()
    };
    let before = at(&p);
    p.presses(Key::Down);
    p.presses(Key::Down);
    let moved = std::iter::zip(&before, at(&p)).filter(|(a, b)| *b - **a == pt(0, 2_540_000));
    assert_eq!(moved.count(), 1);
    // It is still selected.
    assert_eq!(p.has().len(), 1);
    p.command('z');
    p.command('z');
    assert_eq!(at(&p), before);
}
