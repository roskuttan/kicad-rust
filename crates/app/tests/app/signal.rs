//! A signal on a page of its own.

use crate::person::Person;
use ecad_app::input::{Button, Event, Key};

#[test]
fn a_signal_is_followed_over_sheets_and_a_click_goes_there() {
    let (mut p, dir) = Person::with_schematic("signal");
    // Nothing is chosen.
    p.points(20.0, 150.0);
    p.presses(Key::Letter('s'));
    assert!(p.app.signal_words().is_none());
    let before = p.parts();
    p.clicks(90.17, 50.8);
    p.presses(Key::Letter('s'));
    p.wait(0.5);
    let words = p.app.signal_words().expect("it is shown").to_owned();
    assert!(words.contains("R3") && words.ends_with("on 2 sheets"), "{words}");
    // Keys do nothing to the page below it.
    p.presses(Key::Delete);
    assert_eq!(p.parts(), before);

    assert_eq!(p.sheet(), "Root");
    let at = p.app.signal_part("R3").unwrap();
    p.does(Event::Pointer(at));
    // The wheel keeps what is under the pointer there.
    p.does(Event::Wheel(1.0));
    p.wait(0.5);
    let now = p.app.signal_part("R3").unwrap();
    assert!((now[0] - at[0]).abs() < 2.0 && (now[1] - at[1]).abs() < 2.0, "{at:?} {now:?}");
    p.does(Event::Press(Button::Left));
    p.does(Event::Release(Button::Left));
    p.wait(0.5);
    assert!(p.app.signal_words().is_none());
    assert_eq!(p.sheet(), "Power");
    assert!(p.has().iter().any(|h| h.contains("R3")), "{:?}", p.has());

    // Escape only leaves it.
    p.presses(Key::Letter('s'));
    assert!(p.app.signal_words().is_some());
    p.presses(Key::Escape);
    p.wait(0.05);
    assert!(p.app.signal_words().is_none());
    assert_eq!(p.sheet(), "Power");
    std::fs::remove_dir_all(dir).unwrap();
}
