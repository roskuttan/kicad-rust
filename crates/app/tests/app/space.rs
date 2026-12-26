//! The board in 3D.

use crate::person::Person;
use ecad_app::app::Command;
use ecad_app::document::{Document, Target};
use ecad_app::input::{Button, Event, Key, Mods};
use ecad_board::Board;
use ecad_guide::Stage;
use ecad_render3d::glam::{Vec2, vec3};

/// A part on each side, whose models are nowhere, so there are boxes in their places.
const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "test")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (37 "F.SilkS" user) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "VCC")
  (footprint "R" (layer "F.Cu") (at 10 10)
    (property "Reference" "R1" (at 0 -3) (layer "F.SilkS") (effects (font (size 1 1))))
    (fp_rect (start -3 -2) (end 3 2) (stroke (width 0.1) (type solid)) (layer "F.Fab"))
    (pad "1" smd rect (at -2 0) (size 1 1) (layers "F.Cu") (net 1 "VCC"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu"))
    (model "nowhere.step" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))
  (footprint "R" (layer "B.Cu") (at 30 10)
    (property "Reference" "R2" (at 0 -3) (layer "B.SilkS") (effects (font (size 1 1))))
    (fp_rect (start -3 -2) (end 3 2) (stroke (width 0.1) (type solid)) (layer "B.Fab"))
    (pad "1" smd rect (at -2 0) (size 1 1) (layers "B.Cu"))
    (model "nowhere.step" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))
  (gr_rect (start 0 0) (end 40 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))
)"#;

fn person() -> Person {
    Person::at(Document::new("board.kicad_pcb".into(), Board::parse(BOARD).unwrap()))
}

fn alt_3(p: &mut Person) {
    p.does(Event::Mods(Mods { alt: true, ..Mods::default() }));
    p.presses(Key::Letter('3'));
    p.does(Event::Mods(Mods::default()));
    p.wait(1.0);
}

/// Where a point of the board is seen in 3D. Places are in millimetres on the board, whose middle
/// is at 20, 10, and `z` is the height above its middle.
fn at(p: &Person, x: f32, y: f32, z: f32) -> [f64; 2] {
    let size = Vec2::new(1200.0, 800.0);
    let clip = p.app.depth.camera.clip(size, Vec2::ZERO);
    let s = clip.project_point3(vec3(x - 20.0, 10.0 - y, z));
    [((s.x + 1.0) / 2.0 * size.x) as f64, ((1.0 - s.y) / 2.0 * size.y) as f64]
}

fn clicks(p: &mut Person, at: [f64; 2]) {
    p.does(Event::Pointer(at));
    p.does(Event::Press(Button::Left));
    p.does(Event::Release(Button::Left));
}

#[test]
fn there_and_back_shows_the_same() {
    for flipped in [false, true] {
        let mut p = person();
        if flipped {
            p.app.run(Command::Flip);
        }
        p.points(12.0, 7.0);
        p.does(Event::Wheel(8.0));
        p.wait(1.0);
        let before = p.app.camera.view();
        alt_3(&mut p);
        assert!(p.app.in_space());
        // It is the same detail, now at an angle.
        let camera = p.app.depth.camera;
        assert!((0.3..2.8).contains(&camera.tilt) && camera.is_behind() == flipped);
        alt_3(&mut p);
        assert!(!p.app.in_space());
        let after = p.app.camera.view();
        assert_eq!(after.flipped, flipped);
        assert!((after.scale / before.scale - 1.0).abs() < 1e-3);
        assert!((after.center.x - before.center.x).abs() < 2_000, "{after:?} {before:?}");
        assert!((after.center.y - before.center.y).abs() < 2_000, "{after:?} {before:?}");
    }
}

#[test]
fn clicks_select_parts_and_drags_turn() {
    let mut p = person();
    alt_3(&mut p);
    let r1 = at(&p, 10.0, 10.0, 0.9);
    clicks(&mut p, r1);
    assert_eq!(p.has(), ["Part on the front  R1"]);

    // From one side to the other. The selection stays.
    let before = p.app.depth.camera;
    p.does(Event::Pointer([600.0, 400.0]));
    p.does(Event::Press(Button::Left));
    p.does(Event::Pointer([700.0, 400.0]));
    p.does(Event::Release(Button::Left));
    assert!(p.app.depth.camera.turn != before.turn);
    assert_eq!(p.has(), ["Part on the front  R1"]);

    p.presses(Key::Letter('2'));
    p.wait(1.0);
    assert!(p.app.depth.camera.is_behind());
    p.does(Event::Mods(Mods { shift: true, ..Mods::default() }));
    let r2 = at(&p, 30.0, 10.0, -0.9);
    clicks(&mut p, r2);
    p.does(Event::Mods(Mods::default()));
    assert_eq!(p.has(), ["Part on the front  R1", "Part on the back  R2"]);

    clicks(&mut p, [500.0, 740.0]);
    assert!(p.has().is_empty());
}

#[test]
fn parts_change_while_seen_in_3d() {
    let mut p = person();
    alt_3(&mut p);
    let r1 = at(&p, 10.0, 10.0, 0.9);
    clicks(&mut p, r1);
    p.presses(Key::Letter('r'));
    assert!(p.app.in_space());
    p.wait(0.1);
    // It is 6 by 4 mm and stands upright now.
    let end = at(&p, 10.0, 12.7, 0.9);
    p.presses(Key::Escape);
    clicks(&mut p, end);
    assert_eq!(p.has(), ["Part on the front  R1"]);
    p.app.run(Command::Undo);
    p.wait(0.1);
    p.presses(Key::Escape);
    clicks(&mut p, end);
    assert!(p.has().is_empty());
}

#[test]
fn tools_for_the_flat_board_bring_it_back() {
    let mut p = person();
    alt_3(&mut p);
    p.presses(Key::Letter('d'));
    assert!(!p.app.in_space());
    let count = p.doc().board.shapes.len();
    p.clicks(10.0, 15.0);
    p.clicks(30.0, 15.0);
    p.presses(Key::Enter);
    assert_eq!(p.doc().board.shapes.len(), count + 1);
}

#[test]
fn goes_to_what_is_selected_on_its_side() {
    let mut p = person();
    alt_3(&mut p);
    p.app.select(vec![Target::Part(1)]);
    p.presses(Key::Letter('z'));
    p.wait(1.0);
    assert!(p.app.depth.camera.is_behind());
    let seen = at(&p, 30.0, 10.0, -0.8);
    // Between the left edge and the panels on the right.
    assert!((seen[0] - (1200.0 - 276.0) / 2.0).abs() < 60.0, "{seen:?} {:?}", p.app.depth.camera);
}

#[test]
fn a_tip_is_shown_on_the_flat_board() {
    let far = BOARD.replace("(at 10 10)", "(at 90 10)");
    let mut p = Person::at(Document::new("far.kicad_pcb".into(), Board::parse(&far).unwrap()));
    p.waits_for_the_path();
    alt_3(&mut p);
    p.app.look_at_stage(Stage::Placement);
    let i = p.open_in(Stage::Placement).iter().position(|t| t == "R1 is not on the board yet");
    assert!(p.app.in_space());
    p.app.show_tip(i.expect("it is far away"));
    assert!(!p.app.in_space());
    assert_eq!(p.has(), ["Part on the front  R1"]);
}

#[test]
fn the_mask_gets_another_colour_and_one_undo_takes_it_back() {
    let masks = r#"(38 "B.Mask" user) (39 "F.Mask" user) (44"#;
    let board = Board::parse(&BOARD.replace("(44", masks)).unwrap();
    let mut p = Person::at(Document::new("mask.kicad_pcb".into(), board));
    alt_3(&mut p);
    let text = |p: &Person| p.doc().board.doc.write(Default::default());
    let before = text(&p);
    p.app.paint_mask("Black");
    assert_eq!(text(&p).matches(r#"(color "Black")"#).count(), 2, "one for each side");
    assert!(p.app.in_space());
    p.command('z');
    assert_eq!(text(&p), before);
}
