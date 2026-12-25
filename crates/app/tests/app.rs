//! Uses the app as a person would, without a window.

use ecad_app::app::{App, Command, Request};
use ecad_app::document::{Document, Target};
use ecad_app::input::{Button, Event, Key, Mods};
use ecad_app::question::{Next, Question};
use ecad_board::{Board, Layer};
use ecad_scene::{Source, Surface};
use std::path::PathBuf;
use std::sync::Arc;

/// Two parts joined by a track, a track on the back, and a zone under everything.
const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (37 "F.SilkS" user) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "/power/VCC") (net 2 "GND") (net 3 "~{RESET}")
  (footprint "R" (layer "F.Cu") (at 10 10)
    (property "Reference" "R1" (at 0 -3) (layer "F.SilkS") (effects (font (size 1 1))))
    (property "Value" "10k" (at 0 3) (layer "F.SilkS") (hide yes) (effects (font (size 1 1))))
    (pad "1" smd rect (at -2 0) (size 1 1) (layers "F.Cu") (net 2 "GND"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 1 "/power/VCC")))
  (footprint "R" (layer "F.Cu") (at 30 10)
    (property "Reference" "R2" (at 0 -3) (layer "F.SilkS") (effects (font (size 1 1))))
    (pad "1" smd rect (at -2 0) (size 1 1) (layers "F.Cu") (net 1 "/power/VCC"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 3 "~{RESET}")))
  (gr_rect (start 0 0) (end 40 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))
  (segment (start 12 10) (end 28 10) (width 0.5) (layer "F.Cu") (net 1))
  (segment (start 20 5) (end 20 15) (width 0.5) (layer "B.Cu") (net 2))
  (zone (net 2) (net_name "GND") (layer "B.Cu") (hatch edge 0.5)
    (connect_pads (clearance 0.5)) (min_thickness 0.25) (fill yes)
    (polygon (pts (xy 1 1) (xy 39 1) (xy 39 19) (xy 1 19)))
    (filled_polygon (layer "B.Cu") (pts (xy 1 1) (xy 39 1) (xy 39 19) (xy 1 19))))
)"#;

struct Person {
    app: App,
    now: f64,
}

impl Person {
    fn new() -> Person {
        let mut app = App::new([1200, 800], 1.0, Arc::new(|| {}));
        let board = Board::parse(BOARD).expect("the board is valid");
        app.show(Document::new(PathBuf::from("test.kicad_pcb"), board), false);
        let mut p = Person { app, now: 0.0 };
        p.wait(1.0);
        p
    }

    fn does(&mut self, e: Event) {
        self.now += 0.01;
        self.app.update([e], self.now);
    }

    fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds * 100.0) as usize {
            self.now += 0.01;
            self.app.update([], self.now);
        }
    }

    /// Points at a place on the board, in millimetres.
    fn points(&mut self, x: f64, y: f64) {
        let at = self.app.camera.to_screen([x * 1e6, y * 1e6]);
        self.does(Event::Pointer(at));
    }

    fn clicks(&mut self, x: f64, y: f64) {
        self.points(x, y);
        self.does(Event::Press(Button::Left));
        self.does(Event::Release(Button::Left));
    }

    fn drags(&mut self, from: [f64; 2], to: [f64; 2]) {
        self.points(from[0], from[1]);
        self.does(Event::Press(Button::Left));
        self.points(to[0], to[1]);
        self.does(Event::Release(Button::Left));
    }

    fn types(&mut self, text: &str) {
        self.does(Event::Text(text.to_owned()));
    }

    fn presses(&mut self, key: Key) {
        self.does(Event::Key(key));
    }

    fn doc(&self) -> &Document {
        self.app.doc.as_ref().expect("a board is open")
    }

    /// What is selected, in words.
    fn has(&self) -> Vec<String> {
        self.doc().selection.iter().map(|t| self.doc().brief(*t)).collect()
    }
}

#[test]
fn a_click_takes_what_is_on_top_and_the_next_what_is_below() {
    let mut p = Person::new();
    p.clicks(20.0, 10.0);
    assert_eq!(p.has(), ["Track  F.Cu  /power/VCC"]);
    p.wait(1.0);
    p.clicks(20.0, 10.0);
    assert_eq!(p.has(), ["Track  B.Cu  GND"]);
    p.wait(1.0);
    p.clicks(20.0, 10.0);
    assert_eq!(p.has(), ["Zone  B.Cu  GND"]);
    p.wait(1.0);
    p.clicks(20.0, 10.0);
    assert_eq!(p.has(), ["Track  F.Cu  /power/VCC"]);
}

#[test]
fn a_double_click_takes_the_whole_net() {
    let mut p = Person::new();
    p.clicks(20.0, 10.0);
    p.clicks(20.0, 10.0);
    assert_eq!(p.has(), ["Net  /power/VCC"]);
    assert_eq!(p.doc().items_of(&p.doc().selection).len(), 3);
}

#[test]
fn clicks_on_nothing_and_escape_let_go() {
    let mut p = Person::new();
    p.clicks(8.0, 10.0);
    assert_eq!(p.has(), ["Pad  R1 1  GND"]);
    p.clicks(20.0, -3.0);
    assert!(p.has().is_empty());
    p.clicks(10.0, 10.0);
    assert_eq!(p.has(), ["Part on the front  R1"]);
    p.presses(Key::Escape);
    assert!(p.has().is_empty());
}

#[test]
fn shift_adds_and_takes_away() {
    let mut p = Person::new();
    p.clicks(8.0, 10.0);
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.clicks(32.0, 10.0);
    assert_eq!(p.has().len(), 2);
    p.wait(1.0);
    p.clicks(8.0, 10.0);
    assert_eq!(p.has(), ["Pad  R2 2  ~{RESET}"]);
}

#[test]
fn a_box_to_the_right_takes_whole_things_only() {
    let mut p = Person::new();
    p.drags([5.0, 4.0], [22.0, 16.0]);
    assert_eq!(p.has(), ["Part on the front  R1", "Track  B.Cu  GND"]);
    p.drags([22.0, 16.0], [5.0, 4.0]);
    assert_eq!(p.has().len(), 3, "{:?}", p.has());
}

#[test]
fn hidden_layers_cannot_be_clicked() {
    let mut p = Person::new();
    p.app.run(Command::Back);
    p.clicks(20.0, 10.0);
    assert_eq!(p.has(), ["Track  B.Cu  GND"]);
}

#[test]
fn the_board_can_be_used_from_the_back() {
    let mut p = Person::new();
    p.presses(Key::Letter('f'));
    assert!(p.app.camera.flipped());
    p.clicks(20.0, 10.0);
    assert_eq!(p.has(), ["Track  B.Cu  GND"]);
    p.clicks(32.0, 10.0);
    assert_eq!(p.has(), ["Pad  R2 2  ~{RESET}"]);
}

#[test]
fn search_finds_and_goes_there() {
    let mut p = Person::new();
    p.does(Event::Mods(Mods { command: true, ..Mods::default() }));
    p.presses(Key::Letter('k'));
    p.does(Event::Mods(Mods::default()));
    p.types("r");
    p.types("2");
    p.presses(Key::Enter);
    assert!(p.app.palette.is_none());
    assert_eq!(p.has(), ["Part on the front  R2"]);
    p.wait(1.0);
    let at = p.app.camera.to_screen([30e6, 10e6]);
    assert!((at[0] - 462.0).abs() < 5.0, "{at:?} is not in the middle of the free room");
}

#[test]
fn search_shows_a_part_on_a_hidden_layer() {
    let mut p = Person::new();
    p.app.run(Command::Back);
    p.app.go_to(Target::Footprint(0));
    assert!(p.doc().is_visible(Surface::Layer(Layer::F_CU)));
}

#[test]
fn keys_typed_into_the_search_are_not_commands() {
    let mut p = Person::new();
    p.presses(Key::Letter('/'));
    assert!(p.app.palette.is_some());
    p.presses(Key::Letter('f'));
    p.types("f");
    assert!(!p.app.camera.flipped());
    p.presses(Key::Escape);
    assert!(p.app.palette.is_none());
}

#[test]
fn the_middle_button_moves_the_board() {
    let mut p = Person::new();
    p.points(20.0, 10.0);
    let from = p.app.camera.to_screen([20e6, 10e6]);
    p.does(Event::Press(Button::Middle));
    p.does(Event::Pointer([from[0] + 70.0, from[1] - 30.0]));
    p.does(Event::Release(Button::Middle));
    let to = p.app.camera.to_screen([20e6, 10e6]);
    assert!((to[0] - from[0] - 70.0).abs() < 0.1 && (to[1] - from[1] + 30.0).abs() < 0.1);
    assert!(p.has().is_empty());
}

#[test]
fn a_bad_file_is_reported_and_the_board_stays() {
    let mut p = Person::new();
    let file =
        std::env::temp_dir().join(format!("ecad-not-a-board-{}.kicad_pcb", std::process::id()));
    std::fs::write(&file, "(kicad_sch)").expect("a file can be written");
    p.does(Event::File(file.clone()));
    while p.app.is_loading() {
        std::thread::sleep(std::time::Duration::from_millis(1));
        p.wait(0.01);
    }
    let _ = std::fs::remove_file(file);
    assert!(p.app.notice.as_ref().is_some_and(|n| n.error));
    assert_eq!(p.doc().name(), "test");
}

#[test]
fn without_a_board_only_opening_works() {
    let mut app = App::new([800, 600], 2.0, Arc::new(|| {}));
    app.update([Event::Key(Key::Letter('f')), Event::Key(Key::Letter('n'))], 0.1);
    assert!(!app.camera.flipped() && app.requests.is_empty());
    app.run(Command::Open);
    assert_eq!(app.requests, [Request::ChooseFile]);
}

#[test]
fn tracks_follow_each_other_in_the_items() {
    let p = Person::new();
    let d = p.doc();
    for i in 0..d.board.tracks.len() as u32 {
        assert_eq!(d.item(d.first_track + i).source, Source::Track(i));
    }
}

fn mm(p: ecad_geom::Pt) -> [f64; 2] {
    [p.x as f64 / 1e6, p.y as f64 / 1e6]
}

impl Person {
    fn command(&mut self, letter: char) {
        self.does(Event::Mods(Mods { command: true, ..Mods::default() }));
        self.presses(Key::Letter(letter));
        self.does(Event::Mods(Mods::default()));
    }

    fn part(&self, i: usize) -> [f64; 2] {
        mm(self.doc().board.footprints[i].transform.translate)
    }

    fn text(&self) -> String {
        self.doc().board.doc.write(ecad_sexpr::Style::Normal)
    }

    /// Puts the open board into a file of its own.
    fn keeps_in_a_file(&mut self, name: &str) -> PathBuf {
        let file =
            std::env::temp_dir().join(format!("ecad-{name}-{}.kicad_pcb", std::process::id()));
        if let Some(doc) = &mut self.app.doc {
            doc.path = file.clone();
        }
        file
    }
}

#[test]
fn a_selected_part_can_be_dragged_and_lands_on_the_grid() {
    let mut p = Person::new();
    let before = p.text();
    // Not selected yet, so this draws a box.
    p.drags([10.0, 10.0], [10.0, 16.0]);
    assert_eq!(p.part(0), [10.0, 10.0]);
    p.clicks(10.0, 10.0);
    p.wait(1.0);
    p.drags([10.2, 10.1], [13.3, 14.0]);
    assert_eq!(p.part(0), [13.0, 14.0]);
    assert_eq!(p.has(), ["Part on the front  R1"]);
    p.command('z');
    assert_eq!(p.part(0), [10.0, 10.0]);
    assert_eq!(p.text(), before);
    p.command('y');
    assert_eq!(p.part(0), [13.0, 14.0]);
}

#[test]
fn dragging_a_pad_moves_its_part() {
    let mut p = Person::new();
    p.clicks(8.0, 10.0);
    p.wait(1.0);
    p.drags([8.0, 10.0], [8.0, 12.0]);
    assert_eq!(p.part(0), [10.0, 12.0]);
}

#[test]
fn a_move_can_be_turned_flipped_and_dropped() {
    let mut p = Person::new();
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('m'));
    p.points(10.0, 14.0);
    p.presses(Key::Letter('r'));
    p.presses(Key::Letter('f'));
    assert_eq!(p.part(0), [10.0, 10.0], "nothing changes before it is put down");
    p.presses(Key::Escape);
    assert_eq!(p.doc().board.next_undo(), None);
    assert_eq!(p.has(), ["Part on the front  R1"]);

    p.points(10.0, 10.0);
    p.presses(Key::Letter('m'));
    p.presses(Key::Letter('r'));
    p.presses(Key::Letter('f'));
    p.clicks(10.0, 14.0);
    let part = &p.doc().board.footprints[0];
    assert_eq!((mm(part.transform.translate), part.side), ([10.0, 14.0], Layer::B_CU));
    // A quarter turn puts pad 1 below, and flipping from left to right leaves it there.
    assert_eq!(mm(part.pads[0].position), [10.0, 16.0]);
    assert_eq!(p.has(), ["Part on the back  R1"]);
}

#[test]
fn what_is_shown_while_moving_is_what_comes_out() {
    let mut p = Person::new();
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('m'));
    for key in ['r', 'f', 'r', 'r', 'f', 'r', 'f'] {
        p.presses(Key::Letter(key));
    }
    p.points(15.0, 12.0);
    let copper = |s: &ecad_scene::Scene, by: ecad_geom::Pt| {
        let sheets =
            s.sheets.iter().filter(|s| matches!(s.surface, Surface::Layer(l) if l.is_copper()));
        let bars = sheets.flat_map(|s| s.bars.iter().map(|b| (s.surface, *b)));
        let mut all: Vec<String> = bars
            .map(|(on, b)| {
                // Both ends of a bar are alike.
                let along = b.along.map(|v| v.abs().round() as i64);
                let at = [b.center[0] + by.x, b.center[1] + by.y];
                format!("{on:?} {at:?} {along:?} {} {}", b.across, b.radius)
            })
            .collect();
        all.sort();
        all
    };
    let (scene, by) = p.app.in_motion().expect("the part moves");
    let shown = copper(scene, by);
    p.clicks(15.0, 12.0);
    let put = copper(&p.doc().extract(&p.doc().selection), ecad_geom::pt(0, 0));
    assert_eq!(shown.len(), 2);
    assert_eq!(shown, put);
}

#[test]
fn turning_works_without_moving() {
    let mut p = Person::new();
    p.clicks(10.0, 10.0);
    for _ in 0..4 {
        p.presses(Key::Letter('r'));
    }
    assert_eq!(mm(p.doc().board.footprints[0].pads[0].position), [8.0, 10.0]);
    p.presses(Key::Letter('r'));
    assert_eq!(mm(p.doc().board.footprints[0].pads[0].position), [10.0, 12.0]);
}

#[test]
fn copies_follow_the_pointer_and_are_selected() {
    let mut p = Person::new();
    p.clicks(10.0, 10.0);
    p.command('d');
    p.clicks(10.0, 15.0);
    assert_eq!(p.doc().board.footprints.len(), 3);
    assert_eq!(p.has(), ["Part on the front  R1"]);
    let [Target::Footprint(new)] = p.doc().selection[..] else { panic!("one part is selected") };
    assert_eq!(p.part(new as usize), [10.0, 15.0]);
    p.command('z');
    assert_eq!(p.doc().board.footprints.len(), 2);
    assert!(p.has().is_empty());
}

#[test]
fn delete_takes_parts_and_the_tracks_of_a_net() {
    let mut p = Person::new();
    p.clicks(10.0, 10.0);
    p.presses(Key::Delete);
    assert_eq!(p.doc().board.footprints.len(), 1);
    assert!(p.has().is_empty());
    p.clicks(20.0, 10.0);
    p.presses(Key::Letter('n'));
    assert_eq!(p.has(), ["Net  /power/VCC"]);
    p.presses(Key::Delete);
    assert_eq!(p.doc().board.tracks.len(), 1);
    assert_eq!(p.doc().board.footprints[0].pads.len(), 2);
    p.command('z');
    p.command('z');
    assert_eq!((p.doc().board.footprints.len(), p.doc().board.tracks.len()), (2, 2));
}

#[test]
fn locked_things_stay() {
    let mut p = Person::new();
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('l'));
    p.wait(1.0);
    p.drags([10.0, 10.0], [15.0, 15.0]);
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('r'));
    p.presses(Key::Delete);
    assert_eq!((p.part(0), p.doc().board.footprints.len()), ([10.0, 10.0], 2));
    p.presses(Key::Letter('l'));
    p.presses(Key::Delete);
    assert_eq!(p.doc().board.footprints.len(), 1);
}

#[test]
fn unsaved_work_is_not_lost() {
    let mut p = Person::new();
    let file = p.keeps_in_a_file("unsaved");
    p.app.requests.clear();
    p.app.leave(Next::Close);
    assert_eq!(p.app.requests, [Request::Close], "without changes it closes at once");
    p.app.requests.clear();

    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('r'));
    assert_eq!(p.app.requests, [Request::Title(format!("• {}", p.doc().name()))]);
    p.app.requests.clear();
    p.app.leave(Next::Close);
    assert_eq!(p.app.question, Some(Question::Unsaved(Next::Close)));
    p.presses(Key::Escape);
    assert!(p.app.question.is_none() && p.app.requests.is_empty());
    p.app.leave(Next::Close);
    p.presses(Key::Enter);
    assert!(p.app.requests.contains(&Request::Close));
    assert_eq!(std::fs::read_to_string(&file).expect("it was saved"), p.text());

    // Undo leads away from what is saved, and redo back to it.
    p.command('z');
    assert!(p.doc().is_unsaved());
    p.command('y');
    assert!(!p.doc().is_unsaved());
    // After another change nothing leads back to it.
    p.command('z');
    p.presses(Key::Letter('f'));
    assert!(p.doc().is_unsaved());
    p.command('z');
    assert!(p.doc().is_unsaved());
    let _ = std::fs::remove_file(file);
}

#[test]
fn a_file_changed_by_another_program_is_not_overwritten_silently() {
    let mut p = Person::new();
    let file = p.keeps_in_a_file("elsewhere");
    p.command('s');
    std::fs::write(&file, "something else").expect("a file can be written");
    p.command('s');
    assert_eq!(p.app.question, Some(Question::ChangedElsewhere(None)));
    p.presses(Key::Escape);
    assert_eq!(std::fs::read_to_string(&file).expect("it is there"), "something else");
    p.command('s');
    p.presses(Key::Enter);
    assert_eq!(std::fs::read_to_string(&file).expect("it is there"), p.text());
    let _ = std::fs::remove_file(file);
}

#[test]
fn a_board_that_cannot_be_saved_says_so() {
    let mut p = Person::new();
    if let Some(doc) = &mut p.app.doc {
        doc.path = PathBuf::from("/no/such/folder/a.kicad_pcb");
    }
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('r'));
    p.command('s');
    assert!(p.app.notice.as_ref().is_some_and(|n| n.error));
    assert!(p.doc().is_unsaved());
}

impl Person {
    /// The tracks on a layer, each with the lower end first.
    fn tracks(&self, on: Layer) -> Vec<[[f64; 2]; 2]> {
        let tracks = self.doc().board.tracks.iter().filter(|t| t.layer == on);
        let mut all: Vec<_> = tracks
            .map(|t| {
                let (a, b) = (mm(t.start), mm(t.end));
                if a <= b { [a, b] } else { [b, a] }
            })
            .collect();
        all.sort_by(|a, b| a.partial_cmp(b).expect("places are numbers"));
        all
    }
}

#[test]
fn tracks_follow_a_part_and_bend() {
    let mut p = Person::new();
    let before = p.text();
    p.clicks(10.0, 10.0);
    p.wait(1.0);
    p.drags([10.0, 10.0], [10.0, 13.0]);
    assert_eq!(p.tracks(Layer::F_CU), [[[12.0, 13.0], [15.0, 10.0]], [[15.0, 10.0], [28.0, 10.0]]]);
    let [a, .., b] = &p.doc().board.tracks[..] else { panic!("there are three tracks") };
    assert_eq!((a.width, a.net), (b.width, a.net));
    p.command('z');
    assert_eq!(p.text(), before);

    // T leaves them where they are, also while something moves.
    p.presses(Key::Letter('m'));
    p.presses(Key::Letter('t'));
    p.clicks(10.0, 13.0);
    assert_eq!(p.part(0), [10.0, 13.0]);
    assert_eq!(p.tracks(Layer::F_CU), [[[12.0, 10.0], [28.0, 10.0]]]);
}

#[test]
fn tracks_follow_a_turn_but_not_to_the_other_side() {
    let mut p = Person::new();
    p.clicks(10.0, 10.0);
    p.presses(Key::Letter('r'));
    // The pad is above the part now.
    assert_eq!(p.tracks(Layer::F_CU), [[[10.0, 8.0], [12.0, 10.0]], [[12.0, 10.0], [28.0, 10.0]]]);
    p.command('z');
    p.presses(Key::Letter('f'));
    assert_eq!(p.tracks(Layer::F_CU), [[[12.0, 10.0], [28.0, 10.0]]]);
}

#[test]
fn a_track_between_two_moving_parts_goes_along() {
    let mut p = Person::new();
    p.drags([-1.0, -1.0], [34.0, 13.0]);
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    p.clicks(20.0, 10.0);
    p.does(Event::Mods(Mods::default()));
    assert_eq!(p.has(), ["Part on the front  R1", "Part on the front  R2"]);
    p.presses(Key::Letter('m'));
    p.clicks(20.0, 13.0);
    assert_eq!(p.part(0), [10.0, 13.0]);
    assert_eq!(p.tracks(Layer::F_CU), [[[12.0, 13.0], [28.0, 13.0]]]);
}

#[test]
fn a_track_pulled_off_its_pads_stays_joined() {
    let mut p = Person::new();
    p.clicks(20.0, 10.0);
    p.wait(1.0);
    p.drags([20.0, 10.0], [20.0, 12.0]);
    let joined =
        [[[12.0, 10.0], [12.0, 12.0]], [[12.0, 12.0], [28.0, 12.0]], [[28.0, 10.0], [28.0, 12.0]]];
    assert_eq!(p.tracks(Layer::F_CU), joined);
}
