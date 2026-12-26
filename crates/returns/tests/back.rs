//! Small boards of four layers, each with one thing for the current to find its way around.

use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_returns::{Back, Fault, Step};
use ecad_rules::{NoShapes, Rules};

const STACK: &str = r#"(stackup
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "prepreg") (thickness 0.5) (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "In1.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 2" (type "core") (thickness 0.5) (epsilon_r 4.4) (loss_tangent 0.02))
    (layer "In2.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 3" (type "prepreg") (thickness 0.5) (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "B.Cu" (type "copper") (thickness 0.035)))"#;

type Corners<'a> = &'a [(f64, f64)];
const WHOLE: Corners = &[(0.5, 0.5), (59.5, 0.5), (59.5, 29.5), (0.5, 29.5)];
/// From the lower side almost up to the upper one.
const SLOT: Corners =
    &[(0.5, 0.5), (59.5, 0.5), (59.5, 29.5), (31.0, 29.5), (31.0, 5.0), (29.0, 5.0), (29.0, 29.5), (0.5, 29.5)];

fn track(net: &str, layer: &str, from: (f64, f64), to: (f64, f64)) -> String {
    let ((a, b), (c, d)) = (from, to);
    format!(r#"(segment (start {a} {b}) (end {c} {d}) (width 0.2) (layer "{layer}") (net "{net}"))"#)
}

fn via(net: &str, x: f64, y: f64) -> String {
    format!(r#"(via (at {x} {y}) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "{net}"))"#)
}

fn zone(net: &str, layer: &str, corners: Corners) -> String {
    let points: String = corners.iter().map(|(x, y)| format!("(xy {x} {y}) ")).collect();
    format!(
        r#"(zone (net "{net}") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
        (fill yes) (polygon (pts {points})) (filled_polygon (layer "{layer}") (pts {points})))"#
    )
}

/// `pads` has where each is, its net and what the pin is called.
fn part(name: &str, value: &str, at: (f64, f64), pads: &[(f64, f64, &str, &str)]) -> String {
    let pad = |(i, (dx, dy, net, pin)): (usize, &(f64, f64, &str, &str))| {
        let kind = if *pin == "VDD" { "power_in" } else { "bidirectional" };
        format!(
            r#"(pad "{}" smd rect (at {dx} {dy}) (size 0.5 0.5) (layers "F.Cu") (net "{net}") (pinfunction "{pin}") (pintype "{kind}"))"#,
            i + 1
        )
    };
    let ((x, y), pads) = (at, pads.iter().enumerate().map(pad).collect::<String>());
    let library = if name.starts_with('C') { "Capacitor_SMD:C_0402" } else { "Package_DFN:QFN-56" };
    format!(
        r#"(footprint "{library}" (layer "F.Cu") (at {x} {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
        (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {pads})"#
    )
}

/// Two chips 30 mm from each other, each with a hole to ground right beside its pin.
fn chips(net: &str) -> Vec<String> {
    let pads = [(0.0, 0.0, net, "SCK"), (0.0, 1.0, "GND", "GND")];
    let mut out = vec![part("U1", "CHIP", (15.0, 15.0), &pads), part("U2", "CHIP", (45.0, 15.0), &pads)];
    out.extend([15.0, 45.0].map(|x| via("GND", x, 16.0)));
    out
}

fn board(items: &[String]) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
        (setup {STACK})
        (gr_rect (start 0 0) (end 60 30) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {})"#,
        items.concat(),
    );
    Board::parse(text).unwrap()
}

fn back(items: &[String], net: &str) -> Result<Back, Fault> {
    let board = board(items);
    let advisor = Advisor::new(&board, &Rules::load(&board, &NoShapes));
    let net = NetId(board.nets.iter().position(|n| n == net).unwrap() as u32);
    Back::of(&advisor, &board, net)
}

const SCK: &str = "/SPI_SCK";

/// The current through a line across the board at `x`, by how far it is from the track: near it, and all.
fn across(back: &Back, x: f64, near: f64) -> (f64, f64) {
    let step = back.grid.step * 1e-6;
    let column = ((x - f64::from(back.grid.corner.x) * 1e-6) / step) as usize;
    let mut sum = (0.0, 0.0);
    for y in 0..back.grid.count[1] {
        let far = (back.grid.at([0.0, y as f64]).y as f64 * 1e-6 - 15.0).abs();
        let own: f64 = back.quick.flats.iter().map(|f| -f64::from(f.flow[y * back.grid.count[0] + column][0]) * step).sum();
        sum.1 += own;
        // Of the last square only the part that is within.
        sum.0 += own * ((near - far) / step + 0.5).clamp(0.0, 1.0);
    }
    sum
}

#[test]
fn over_a_whole_plane_it_comes_back_right_below() {
    let mut items = chips(SCK);
    items.extend([track(SCK, "F.Cu", (15.0, 15.0), (45.0, 15.0)), zone("GND", "In1.Cu", WHOLE)]);
    let back = back(&items, SCK).unwrap();
    let height: f64 = 0.5 + 0.026;
    for near in [height, 2.0_f64 * height, 5.0 * height] {
        // As in books: the current falls with the square of the distance.
        let wanted = 2.0 / std::f64::consts::PI * (near / height).atan();
        let (own, all) = across(&back, 30.0, near);
        println!("{near:.2} mm: {own:.3} of {all:.3}, in books {wanted:.3}");
        assert!((all - 1.0).abs() < 0.01 && (own - wanted).abs() < 0.03);
    }
    println!("near {} aside {} area {} least {}", back.quick.near, back.quick.aside, back.quick.area, back.least);
    assert!((back.least - 30.0 * height).abs() < 0.1);
    assert!(back.quick.area < 1.3 * back.least, "{}", back.quick.area);
    assert!(back.quick.near > 0.75 && back.quick.aside < 4.0);
    // A slow one spreads over the whole board.
    let slow = back.slow.as_ref().unwrap();
    assert!(slow.near < 0.6 * back.quick.near, "{}", slow.near);
}

#[test]
fn a_slot_sends_it_around() {
    let mut items = chips(SCK);
    items.extend([track(SCK, "F.Cu", (15.0, 15.0), (45.0, 15.0)), zone("GND", "In1.Cu", SLOT)]);
    let around = back(&items, SCK).unwrap();
    println!("near {} aside {} area {}", around.quick.near, around.quick.aside, around.quick.area);
    // The end of the slot is 10 mm away.
    assert!((9.5..12.0).contains(&around.quick.aside), "{}", around.quick.aside);
    assert!(around.quick.area > 2.0 * around.least);
    let worst = around.quick.worst.unwrap();
    assert!((29_000_000..31_000_000).contains(&worst.x) && worst.y < 6_000_000, "{worst:?}");

    // Another layer of ground below takes most of it, through holes beside the slot.
    items.push(zone("GND", "In2.Cu", WHOLE));
    items.extend([(28.0, 15.5), (32.0, 15.5), (28.0, 14.5), (32.0, 14.5)].map(|(x, y)| via("GND", x, y)));
    let through = back(&items, SCK).unwrap();
    println!("near {} aside {} area {}", through.quick.near, through.quick.aside, through.quick.area);
    assert!(through.quick.aside < 4.0 && through.quick.area < 0.5 * around.quick.area);
    assert!(through.quick.jumps.iter().any(|j| j.amps.abs() > 0.1));
}

#[test]
fn from_one_supply_to_another_it_takes_a_capacitor() {
    let left: Corners = &[(0.5, 0.5), (29.8, 0.5), (29.8, 29.5), (0.5, 29.5)];
    let right: Corners = &[(30.2, 0.5), (59.5, 0.5), (59.5, 29.5), (30.2, 29.5)];
    let mut items = chips(SCK);
    items.extend([track(SCK, "F.Cu", (15.0, 15.0), (45.0, 15.0)), zone("GND", "In1.Cu", left), zone("+3V3", "In1.Cu", right)]);
    // The second chip only knows ground.
    items.push(part("C1", "100nF", (30.0, 22.0), &[(-1.0, 0.0, "GND", ""), (1.0, 0.0, "+3V3", "")]));
    items.push(part("U3", "CHIP", (50.0, 5.0), &[(0.0, 0.0, "+3V3", "VDD"), (0.0, 1.0, "GND", "GND")]));
    assert_eq!(back(&items, SCK), Err(Fault::Apart));
    items.push(zone("GND", "In2.Cu", WHOLE));
    items.extend([via("GND", 28.5, 22.0), via("+3V3", 31.5, 22.0)]);
    // Another one near the end leads into that area.
    items.extend([part("C2", "100nF", (45.0, 18.0), &[(-1.0, 0.0, "GND", ""), (1.0, 0.0, "+3V3", "")]), via("GND", 43.5, 18.0), via("+3V3", 46.5, 18.0)]);
    let found = back(&items, SCK).unwrap();
    let cap = found.quick.jumps.iter().find(|j| j.part.is_some()).unwrap();
    println!("{:.3} through it", cap.amps);
    assert!(cap.amps.abs() > 0.02);
}

#[test]
fn the_lines_of_a_pair_are_the_way_back_of_each_other() {
    let pads = [(0.0, 0.0, "/USB_D+", "D+"), (0.0, 0.6, "/USB_D-", "D-"), (0.0, 2.0, "GND", "GND")];
    let mut items = vec![part("U1", "CHIP", (15.0, 15.0), &pads), part("U2", "CHIP", (45.0, 15.0), &pads)];
    items.extend([track("/USB_D+", "F.Cu", (15.0, 15.0), (45.0, 15.0)), track("/USB_D-", "F.Cu", (15.0, 15.6), (45.0, 15.6))]);
    items.push(zone("GND", "In1.Cu", WHOLE));
    let back = back(&items, "/USB_D-").unwrap();
    assert_eq!(back.ways.len(), 2);
    assert_eq!(back.ways[0].ends[0].part, back.ways[1].ends[0].part);
    assert!(back.slow.is_none() && back.quick.paths.is_empty());
    // Both together leave less in the ground than either would alone.
    let (.., all) = across(&back, 30.0, 1.0);
    assert!(all.abs() < 0.02, "{all}");
}

#[test]
fn it_goes_over_holes_and_small_parts() {
    let mut items = chips(SCK);
    items.extend([track(SCK, "F.Cu", (15.0, 15.0), (30.0, 15.0)), track(SCK, "B.Cu", (30.0, 15.0), (45.0, 20.0)), via(SCK, 30.0, 15.0)]);
    items.extend([via(SCK, 45.0, 20.0), track(SCK, "F.Cu", (45.0, 20.0), (45.0, 15.0))]);
    items.extend([zone("GND", "In1.Cu", WHOLE), zone("GND", "In2.Cu", WHOLE)]);
    let alone = back(&items, SCK).unwrap();
    assert_eq!(alone.ways[0].steps.iter().filter(|s| matches!(s, Step::Hole { .. })).count(), 2);
    items.push(via("GND", 30.0, 16.0));
    let with = back(&items, SCK).unwrap();
    println!("area {} and {}, aside {} and {}", alone.quick.area, with.quick.area, alone.quick.aside, with.quick.aside);
    assert!(with.quick.aside < 0.6 * alone.quick.aside);
}
