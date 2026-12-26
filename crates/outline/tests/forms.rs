use ecad_board::Board;
use ecad_geom::{MM, pt};
use ecad_outline::{Corner, Form, Kind, find, put, room};

const BLANK: &str = r#"(kicad_pcb (version 20241229) (generator "test") (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)))"#;

fn blank() -> Board {
    Board::parse(BLANK).unwrap()
}

fn with(form: Form) -> Board {
    let mut board = blank();
    board.edit("", |e| put(e, None, &form.paths(pt(100 * MM, 80 * MM)), false)).unwrap();
    board
}

#[test]
fn shapes_are_written_and_read() {
    let all = [
        "40x30", "40.5x30 r3", "circle 50", "ring 60/20", "L 60x40/30x20",
        "L 60x40/30x20 r2 bottom left",
    ];
    for text in all {
        assert_eq!(text.parse::<Form>().unwrap().to_string(), text);
    }
    assert_eq!("40mm x 30".parse::<Form>().ok(), None);
    assert_eq!("Round 50mm".parse(), Ok(Form::Circle { diameter: 50 * MM }));
    let why = |t: &str| t.parse::<Form>().unwrap_err();
    assert_eq!(why("ring 20/60"), "The hole has to be smaller than the board");
    assert_eq!(why("40x30 r16"), "The corners can have a radius of 15 mm at most");
    assert_eq!(why("circle 0"), "Diameter has to be 1 mm or more");
    assert!(why("star 5").starts_with("A shape is written as"));
}

#[test]
fn a_shape_is_found_again_with_its_sizes() {
    let mut all: Vec<Form> = Kind::ALL.iter().map(|k| Form::with_room(*k, 1300.0)).collect();
    all.extend(Corner::ALL.map(|c| {
        let text = format!("L 60x41/33.5x20 r2.5 {}", c.name());
        text.parse::<Form>().unwrap()
    }));
    let more = ["3x3", "40.5x30 r15", "circle 7.62", "ring 60/3.2", "100x100", "400x300 r1"];
    all.extend(more.map(|t| t.parse::<Form>().unwrap()));
    for form in all {
        let board = with(form);
        let found = find(&board).unwrap();
        assert_eq!(found.form, Some(form), "{form}");
        assert!(found.center().distance(pt(100 * MM, 80 * MM)) < 2000.0, "{form}");
        assert_eq!(found.edge.len(), board.shapes.len(), "{form}");
        let closed = ecad_shape::closed::board_area(&board, 5000);
        assert!(closed.is_good, "{form}: {:?}", closed.faults);
        let area = closed.area.area().abs() / 1e12;
        assert!((area - form.area()).abs() < form.area() * 0.003, "{form}: {area}");
    }
}

#[test]
fn another_shape_keeps_the_holes_that_fit() {
    let mut board = with("60x40".parse().unwrap());
    let hole = |x: i32| {
        format!(
            r#"(gr_circle (center {x} 80) (end {} 80) (stroke (width 0.05) (type solid))
            (fill none) (layer "Edge.Cuts"))"#,
            x + 2
        )
    };
    board.edit("", |e| e.add(&hole(95)).and_then(|_| e.add(&hole(125)))).unwrap();
    let old = find(&board).unwrap();
    assert_eq!((old.form, old.edge.len()), ("60x40".parse().ok(), 1));
    let form: Form = "circle 40".parse().unwrap();
    let (new, lost) =
        board.edit("", |e| put(e, Some(&old), &form.paths(old.center()), false)).unwrap();
    assert_eq!((new.len(), lost, board.shapes.len()), (1, 1, 2));
    assert_eq!(find(&board).unwrap().form, Some(form));
    board.undo();
    assert_eq!(find(&board).unwrap().form, old.form);
}

#[test]
fn sizes_are_changed_one_at_a_time() {
    let form: Form = "40x30 r15".parse().unwrap();
    // The corners follow when there is less room.
    assert_eq!(form.with(1, 20 * MM).unwrap().to_string(), "40x20 r10");
    assert!(form.with(2, 16 * MM).is_err());
    assert!(form.with(0, 0).is_err());
    let ell: Form = "L 60x40/30x20".parse().unwrap();
    assert_eq!(ell.pulled(30 * MM, 80 * MM).to_string(), "L 30x80/15x40");
    let grown = |t: &str, area| t.parse::<Form>().unwrap().grown_to(area).to_string();
    assert_eq!(grown("40x30 r3", 4800.0), "80.5x60.5 r3");
    assert_eq!(grown("ring 30/20", 1000.0), "ring 41/20");
    assert_eq!(grown("circle 50", 100.0), "circle 50");
    assert_eq!("ring 60/20".parse::<Form>().unwrap().pulled(90 * MM, 5).to_string(), "ring 90/30");
}

#[test]
fn a_new_shape_has_room_for_the_parts() {
    assert_eq!(room(&blank()), 0.0);
    for kind in Kind::ALL {
        let form = Form::with_room(kind, 2000.0);
        assert!(form.area() >= 1950.0 && form.area() < 2400.0, "{form}: {}", form.area());
        assert_eq!(form.kind(), kind);
    }
}
