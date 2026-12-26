//! Preferences.

use crate::person::Person;
use ecad_app::app::{Command, Request};
use ecad_app::document::Document;
use ecad_app::facts::Unit;
use ecad_app::film::Films;
use ecad_app::input::{Event, Key};
use ecad_app::prefs::{Card, Prefs};
use ecad_app::update::BLANK;
use ecad_board::Board;

fn person() -> Person {
    Person::at(Document::new("board.kicad_pcb".into(), Board::parse(BLANK).unwrap()))
}

impl Person {
    fn clicks_at(&mut self, x: f64, y: f64) {
        use ecad_app::input::Button;
        self.does(Event::Pointer([x, y]));
        self.does(Event::Press(Button::Left));
        self.does(Event::Release(Button::Left));
    }
}

#[test]
fn the_page_opens_and_closes_and_keeps_what_was_chosen() {
    let mut p = person();
    p.command(',');
    assert!(p.app.requests.contains(&Request::FindCards));
    let card = Card { name: "A card".to_owned(), software: false, draws: true };
    p.does(Event::Cards(vec![card]));
    p.wait(0.2);
    // Keys are for the page now.
    p.presses(Key::Letter('u'));
    assert_eq!(p.app.prefs, Prefs::default());
    p.presses(Key::Escape);
    p.app.requests.clear();
    p.presses(Key::Letter('u'));
    assert_eq!(p.app.prefs.unit, Unit::Mil);
    assert_eq!((p.app.unit, p.app.requests.contains(&Request::Prefs)), (Unit::Mil, true));
}

#[test]
fn sizes_and_cores_take_effect_at_once() {
    let mut p = person();
    let cores = ecad_compute::cores();
    p.app.run(Command::Preferences);
    p.wait(0.2);
    // The page is in the middle of the window, 520 points wide.
    let (right, top) = (600.0 + 260.0 - 24.0, (800.0 - 600.0) * 0.4 + 18.0 + 36.0);
    p.clicks_at(right - 19.0, top + 40.0 + 16.0);
    assert_eq!(p.app.prefs.size, 110);
    assert!((p.app.ui.scale - 1.1).abs() < 1e-6);
    p.app.set_prefs(Prefs::default());
    p.wait(0.2);
    p.clicks_at(right - 30.0, top + 80.0 + 16.0);
    assert_eq!(p.app.films(), Films::Off);
    let keys = top + 120.0 + 32.0 + 74.0;
    p.clicks_at(right - 460.0, keys + 54.0);
    assert!(!p.app.prefs.keep_parts);
    p.clicks_at(right - 168.0 + 19.0, keys + 68.0 + 46.0 + 16.0);
    let used = cores.saturating_sub(1).max(1);
    let less = used.saturating_sub(1).max(1);
    assert_eq!(p.app.compute.pool.current_num_threads(), less);
    // Next to the page.
    p.clicks_at(200.0, 700.0);
    p.presses(Key::Letter('u'));
    assert_eq!(p.app.prefs.unit, Unit::Mil);
}

#[test]
fn the_name_of_the_app_and_whose_work_it_is_can_be_found() {
    let mut p = person();
    p.app.run(Command::Start);
    p.clicks_button("about");
    p.wait(0.1);
    p.presses(Key::Letter('r'));
    assert!(p.app.place_of_button("choose colours").is_none());
    assert!(p.app.is_about_open());
    p.presses(Key::Escape);
    p.wait(0.1);
    assert!(!p.app.is_about_open());
}
