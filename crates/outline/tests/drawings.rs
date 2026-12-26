//! Outlines from drawings. `case.dxf` is the lid of a small case: a wall drawn with two lines, a
//! recess for a socket, four posts as a block, an oval window, axes, a hidden frame and a word.

use ecad_geom::{MM, pt};
use ecad_outline::{Path, Piece, Plan};

const CASE: &[u8] = include_bytes!("case.dxf");

fn entities(all: &str) -> String {
    let words = |s: &str| s.split_whitespace().map(|w| format!("{w}\n")).collect::<String>();
    words(&format!("0 SECTION 2 ENTITIES {all} 0 ENDSEC 0 EOF"))
}

fn line(a: [f64; 2], b: [f64; 2]) -> String {
    format!(" 0 LINE 8 0 10 {} 20 {} 11 {} 21 {}", a[0], a[1], b[0], b[1])
}

fn around(corners: &[[f64; 2]]) -> String {
    let next = |i: usize| corners[(i + 1) % corners.len()];
    corners.iter().enumerate().map(|(i, a)| line(*a, next(i))).collect()
}

fn size(p: &Path) -> (f64, f64) {
    let (w, h) = p.bounds().size();
    let mm = |v: i64| (v as f64 / 1e4).round() / 100.0;
    (mm(w), mm(h))
}

fn read(all: &str) -> Plan {
    Plan::read(entities(all).as_bytes()).unwrap()
}

#[test]
fn a_board_goes_into_a_case() {
    let plan = Plan::read(CASE).unwrap();
    // Inside of the wall, with some play, the posts and the window.
    assert_eq!((plan.drawing.loops.len(), plan.holes.len(), plan.gap), (7, 5, MM / 2));
    let paths = plan.paths_at(pt(100 * MM, 100 * MM)).unwrap();
    assert_eq!(size(&paths[0]), (78.0, 47.0));
    assert_eq!(paths.iter().filter(|p| matches!(p.0[..], [Piece::Circle(..)])).count(), 4);
    // The arcs of the case keep their centres, and nothing is drawn in more pieces than before.
    assert_eq!(paths[0].0.len(), 12);
    // Downwards on the board is downwards in the drawing: the recess is a little above the middle
    // in both, on the right.
    let recess = paths[0].0.iter().find_map(|p| match p {
        Piece::Line(a, b) if a.x == b.x && a.x > 100 * MM && a.x < 138 * MM => Some((a.x, a.y / 2 + b.y / 2)),
        _ => None,
    });
    assert_eq!(recess, Some((136 * MM, 100 * MM)));

    let mut outer = plan.clone();
    outer.choose(0);
    outer.gap = 0;
    assert_eq!(size(&outer.paths().unwrap()[0]), (84.0, 54.0));
    assert!(outer.is_within(6) && outer.is_within(1) && !outer.is_within(0));
}

#[test]
fn units_are_as_said_or_as_likely() {
    let box_of = |w: f64, h: f64| around(&[[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]);
    let with = |unit: &str, all: String| {
        let head = format!("0 SECTION 2 HEADER {unit} 0 ENDSEC ").split_whitespace().map(|w| format!("{w}\n")).collect::<String>();
        Plan::read((head + &entities(&all)).as_bytes()).unwrap()
    };
    let is = |p: &Plan| (size(&p.drawing.loops[0].path), p.drawing.is_guess);
    assert_eq!(is(&with("9 $INSUNITS 70 1", box_of(2.0, 1.0))), ((50.8, 25.4), false));
    assert_eq!(is(&with("9 $INSUNITS 70 5", box_of(4.0, 3.0))), ((40.0, 30.0), false));
    // Says metres, but nobody makes a board of 60 m.
    assert_eq!(is(&with("9 $INSUNITS 70 6", box_of(60.0, 40.0))), ((60.0, 40.0), true));
    assert_eq!(is(&with("9 $MEASUREMENT 70 0", box_of(3.0, 2.0))), ((76.2, 50.8), true));
    let own = read(&box_of(60.0, 40.0));
    assert_eq!(is(&own), ((60.0, 40.0), true));
    assert_eq!(size(&own.in_unit(25.4).unwrap().paths().unwrap()[0]), (1524.0, 1016.0));
    assert!(own.in_unit(1000.0).is_err());
}

#[test]
fn small_gaps_are_closed_and_loose_lines_left_out() {
    let plan = read(
        &[
            line([0.0, 0.0], [50.0, 0.0]),
            // Off by 0.3 mm, and by a hair.
            line([50.0, 0.3], [50.0, 30.0]),
            line([50.001, 30.0], [0.0, 30.0]),
            // The other way around, twice.
            line([0.0, 0.0], [0.0, 30.0]),
            line([0.0, 30.0], [0.0, 0.0]),
            // An axis that touches the edge, and one that does not.
            line([0.0, 0.0], [-10.0, -10.0]),
            line([10.0, 15.0], [40.0, 15.0]),
        ]
        .concat(),
    );
    let d = &plan.drawing;
    assert_eq!((d.loops.len(), d.mended, d.open), (1, 1, 2));
    assert_eq!(plan.paths().unwrap()[0].0.len(), 4);
}

#[test]
fn a_line_across_makes_no_hole() {
    // A box with a wall across it, and a hole in one half.
    let plan = read(
        &[
            around(&[[0.0, 0.0], [20.0, 0.0], [50.0, 0.0], [50.0, 30.0], [20.0, 30.0], [0.0, 30.0]]),
            line([20.0, 0.0], [20.0, 30.0]),
            " 0 CIRCLE 8 0 10 35 20 15 40 2".into(),
        ]
        .concat(),
    );
    assert_eq!(plan.drawing.loops.len(), 4);
    assert_eq!(size(&plan.paths().unwrap()[0]), (50.0, 30.0));
    assert!(plan.holes.is_empty(), "it is in the right half first");
    let mut half = plan.clone();
    half.choose(1);
    assert_eq!((size(&half.paths().unwrap()[0]), half.holes.len()), ((30.0, 30.0), 1));
}

#[test]
fn curves_are_drawn_with_arcs() {
    // A slot, mirrored by looking at it from below, and an ellipse and a spline.
    let slot = " 0 LWPOLYLINE 8 0 70 1 230 -1 10 -10 20 0 10 -30 20 0 42 -1 10 -30 20 6 10 -10 20 6 42 -1";
    let plan = read(slot);
    let paths = plan.paths().unwrap();
    assert_eq!((size(&paths[0]), paths[0].0.len()), ((26.0, 6.0), 4));
    assert!((paths[0].area() - (120.0 + std::f64::consts::PI * 9.0)).abs() < 0.05);

    let oval = read(" 0 ELLIPSE 8 0 10 0 20 0 11 20 21 0 40 0.5 41 0 42 6.283185307179586");
    let edge = &oval.paths().unwrap()[0];
    assert!((edge.area() - std::f64::consts::PI * 200.0).abs() < 0.3, "{}", edge.area());
    assert!((8..80).contains(&edge.0.len()), "{}", edge.0.len());

    // One Bézier curve back to its start.
    let drop = " 0 SPLINE 8 0 70 8 71 3 40 0 40 0 40 0 40 0 40 1 40 1 40 1 40 1 \
         10 0 20 0 10 40 20 30 10 -40 20 30 10 0 20 0";
    let area = read(drop).paths().unwrap()[0].area();
    assert!((area - 360.0).abs() < 0.3, "{area}");
}

#[test]
fn half_circles_stay_half_with_a_gap() {
    let mut plan = read(&(line([-10.0, 0.0], [10.0, 0.0]) + " 0 ARC 8 0 10 0 20 0 40 10 50 0 51 180"));
    plan.gap = MM;
    let edge = &plan.paths().unwrap()[0];
    assert_eq!(edge.0.len(), 2);
    // A half circle of 9 mm that lost 1 mm at its straight side.
    assert!((edge.area() - (127.234 - 17.963)).abs() < 0.05, "{}", edge.area());
    plan.gap = 6 * MM;
    assert!(plan.paths().is_err());
}

#[test]
fn a_named_layer_is_the_board() {
    let frame = around(&[[0.0, 0.0], [297.0, 0.0], [297.0, 210.0], [0.0, 210.0]]);
    let board = around(&[[50.0, 50.0], [90.0, 50.0], [90.0, 80.0], [50.0, 80.0]]);
    let part = around(&[[60.0, 60.0], [70.0, 60.0], [70.0, 70.0], [60.0, 70.0]]);
    let all = frame + &board + &part;
    // Without a name it is not the paper.
    assert_eq!(size(&read(&all).paths().unwrap()[0]), (40.0, 30.0));
    let named = all.replace("LINE 8 0 10 60", "LINE 8 PCB_Outline 10 60");
    assert_eq!(size(&read(&named).paths().unwrap()[0]), (10.0, 10.0));
}

#[test]
fn binary_files_say_the_same() {
    let text = std::str::from_utf8(CASE).unwrap();
    let mut lines = text.lines();
    let mut binary = b"AutoCAD Binary DXF\r\n\x1a\0".to_vec();
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        let code: i16 = code.trim().parse().unwrap();
        binary.extend(code.to_le_bytes());
        match code {
            10..=59 | 210..=239 => binary.extend(value.parse::<f64>().unwrap().to_le_bytes()),
            60..=79 => binary.extend(value.parse::<i16>().unwrap().to_le_bytes()),
            90..=99 => binary.extend(value.parse::<i32>().unwrap().to_le_bytes()),
            _ => binary.extend([value.as_bytes(), b"\0"].concat()),
        }
    }
    let (a, b) = (Plan::read(CASE).unwrap(), Plan::read(&binary).unwrap());
    assert_eq!(a.paths().unwrap(), b.paths().unwrap());
    // Cut off anywhere it says so, or reads what is there, but never breaks.
    for end in (0..binary.len()).step_by(37) {
        let _ = Plan::read(&binary[..end]);
        let _ = Plan::read(&CASE[..end.min(CASE.len())]);
    }
    assert!(Plan::read(b"(kicad_pcb)").is_err());
}
