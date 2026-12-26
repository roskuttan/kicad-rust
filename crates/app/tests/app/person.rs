//! Someone who points, clicks and types.

use ecad_app::app::App;
use ecad_app::document::Document;
use ecad_app::input::{Button, Event, Key, Mods};
use std::sync::Arc;

pub struct Person {
    pub app: App,
    pub now: f64,
}

impl Person {
    pub fn at(doc: Document) -> Person {
        let mut app = App::new([1200, 800], 1.0, Arc::new(|| {}));
        app.show(doc, false);
        let mut p = Person { app, now: 0.0 };
        p.wait(1.0);
        p
    }

    pub fn does(&mut self, e: Event) {
        self.now += 0.01;
        self.app.update([e], self.now);
        self.waits_until_it_is_down();
    }

    pub fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds * 100.0) as usize {
            self.now += 0.01;
            self.app.update([], self.now);
        }
        self.waits_until_it_is_down();
    }

    /// The router may need a moment for the tracks of a part that was put down.
    fn waits_until_it_is_down(&mut self) {
        while self.app.is_landing() {
            std::thread::sleep(std::time::Duration::from_millis(1));
            self.now += 0.01;
            self.app.update([], self.now);
        }
    }

    /// Until the router has done all that was asked for.
    pub fn waits_for_the_router(&mut self) {
        while self.app.is_routing() {
            self.wait(0.01);
        }
    }

    /// Points at a place on the board, in millimetres.
    pub fn points(&mut self, x: f64, y: f64) {
        let at = self.app.camera.to_screen([x * 1e6, y * 1e6]);
        self.does(Event::Pointer(at));
    }

    pub fn clicks(&mut self, x: f64, y: f64) {
        self.points(x, y);
        self.does(Event::Press(Button::Left));
        self.does(Event::Release(Button::Left));
    }

    pub fn drags(&mut self, from: [f64; 2], to: [f64; 2]) {
        self.points(from[0], from[1]);
        self.does(Event::Press(Button::Left));
        self.points(to[0], to[1]);
        self.does(Event::Release(Button::Left));
    }

    pub fn types(&mut self, text: &str) {
        self.does(Event::Text(text.to_owned()));
    }

    pub fn presses(&mut self, key: Key) {
        self.does(Event::Key(key));
    }

    /// Clicks a button by its name.
    pub fn clicks_button(&mut self, name: &str) {
        self.wait(0.05);
        let at = self.app.place_of_button(name).unwrap_or_else(|| panic!("there is no {name}"));
        self.does(Event::Pointer(at));
        self.does(Event::Press(Button::Left));
        self.does(Event::Release(Button::Left));
    }

    /// Ctrl and a letter.
    pub fn command(&mut self, letter: char) {
        self.does(Event::Mods(Mods { command: true, ..Mods::default() }));
        self.presses(Key::Letter(letter));
        self.does(Event::Mods(Mods::default()));
    }

    pub fn doc(&self) -> &Document {
        self.app.doc.as_ref().expect("a board is open")
    }

    /// What is selected, in words.
    pub fn has(&self) -> Vec<String> {
        self.doc().selection.iter().map(|t| self.doc().brief(*t)).collect()
    }
}
