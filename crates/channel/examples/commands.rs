//! Commands from a controller to four DDR3 chips: what the gap between the lines and the order of the
//! chips do to them. `commands` prints the worst eye for each. The gaps that `ecad-classes` asks for come
//! from here.

use ecad_advice::Advisor;
use ecad_board::Board;
use ecad_channel::Eyes;
use ecad_rules::{NoShapes, Rules};

/// Between F.Cu or In2.Cu and the next plane, in millimetres.
const HEIGHTS: [f64; 2] = [0.1, 0.2];
/// Gaps, as parts of that height.
const GAPS: [f64; 6] = [0.75, 1.0, 1.5, 2.0, 3.0, 5.0];
const LINES: usize = 7;

struct Case {
    height: f64,
    width: f64,
    gap: f64,
    is_inner: bool,
    /// From chip to chip, or the controller in the middle with a branch to each side.
    is_chain: bool,
}

fn board(c: &Case) -> Board {
    let layer = if c.is_inner { "In2.Cu" } else { "F.Cu" };
    let whole = "(xy 1 1) (xy 199 1) (xy 199 59) (xy 1 59)";
    let at = |i: usize| 20.0 + i as f64 * (c.width + c.gap);
    let part = |lib: &str, name: &str, value: &str, x: f64, pads: &[(f64, String, String)]| {
        let pads: String = (pads.iter().enumerate())
            .map(|(i, (y, net, pin))| {
                format!(
                    r#"(pad "{}" smd rect (at 0 {y}) (size 0.05 0.05) (layers "{layer}") (net "{net}") (pinfunction "{pin}") (pintype "bidirectional"))"#,
                    i + 1
                )
            })
            .collect();
        format!(
            r#"(footprint "{lib}" (layer "F.Cu") (at {x} 0) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {pads})"#
        )
    };
    let lines = |pin: fn(usize) -> String| (0..LINES).map(move |i| (at(i), format!("/A{i}"), pin(i)));
    let mut parts = String::new();
    let from = if c.is_chain { 20.0 } else { 78.0 };
    parts += &part("Package_BGA:BGA", "U9", "FPGA", from, &lines(|i| format!("P{i}")).collect::<Vec<_>>());
    for (k, x) in [60.0, 72.0, 84.0, 96.0].into_iter().enumerate() {
        let mut pads: Vec<_> = lines(|i| format!("A{i}")).collect();
        let more = ["CK", "DQ0", "DQ1", "DQ2", "DQ3", "DQS", "~{RAS}", "~{RESET}", "ODT"];
        pads.extend(more.iter().zip(0..).map(|(p, j)| (45.0 + f64::from(j), format!("/x{k}{j}"), (*p).to_owned())));
        parts += &part("Package_BGA:BGA", &format!("U{}", k + 1), "MT41K256M16", x, &pads);
    }
    for i in 0..LINES {
        // The other pad lies apart.
        let r = [(at(i), format!("/A{i}"), String::new()), (50.0, "VTT".to_owned(), String::new())];
        parts += &part("Resistor_SMD:R_0402", &format!("R{i}"), "50", 102.0, &r);
        parts += &format!(
            r#"(segment (start {} {y}) (end 102 {y}) (width {}) (layer "{layer}") (net "/A{i}"))"#,
            if c.is_chain { 20.0 } else { 60.0 },
            c.width,
            y = at(i)
        );
    }
    let c = [(50.0, "VTT".to_owned(), String::new()), (51.0, "GND".to_owned(), String::new())];
    parts += &part("Capacitor_SMD:C_0402", "C1", "100n", 104.0, &c);
    let zone = |l: &str| {
        format!(
            r#"(zone (net "GND") (layer "{l}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
            (fill yes) (polygon (pts {whole})) (filled_polygon (layer "{l}") (pts {whole})))"#
        )
    };
    let copper = ["F.Cu", "In1.Cu", "In2.Cu", "In3.Cu", "In4.Cu", "B.Cu"];
    let heights = [c.height, 1.1 * c.height, 1.5 * c.height, 0.6, c.height];
    let mut stack = String::new();
    for (i, l) in copper.iter().enumerate() {
        stack += &format!(r#"(layer "{l}" (type "copper") (thickness 0.0175))"#);
        if let Some(h) = heights.get(i) {
            stack += &format!(r#"(layer "dielectric {}" (type "prepreg") (thickness {h}) (epsilon_r 4.2) (loss_tangent 0.02))"#, i + 1);
        }
    }
    let ground = part("Package_BGA:BGA", "G1", "x", 150.0, &[(30.0, "GND".into(), "GND".into()), (31.0, "GND".into(), "GND".into())]);
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (8 "In3.Cu" signal) (10 "In4.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (25 "Edge.Cuts" user))
        (setup (stackup {stack}))
        (gr_rect (start 0 0) (end 200 60) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {parts}{ground}{}{}{})"#,
        zone("In1.Cu"), zone("In3.Cu"), zone("In4.Cu")
    );
    Board::parse(text).unwrap()
}

/// The worst eye of the middle lines: its height, echoes and neighbours, in volts.
fn worst(board: &Board) -> Option<(f64, f64, f64, f64)> {
    let advisor = Advisor::new(board, &Rules::load(board, &NoShapes));
    let eyes = Eyes::new(&advisor, board, |_| None);
    let sights = eyes.sights(|nets| nets.iter().any(|n| board.nets[n.0 as usize] == "/A3"));
    let sight = sights.iter().min_by(|a, b| a.height().total_cmp(&b.height()))?;
    Some((sight.height(), sight.eye.full, sight.eye.echoes, sight.eye.noise))
}

fn main() {
    println!("worst of the four chips, in mV; a receiver needs 300");
    for is_inner in [false, true] {
        for height in HEIGHTS {
            // About 50 ohms.
            let width = if is_inner { 1.0 * height } else { 1.7 * height };
            for is_chain in [true, false] {
                print!("{} {height} mm, {}", if is_inner { "inside " } else { "outside" }, if is_chain { "chain " } else { "branch" });
                for part in GAPS {
                    let found = worst(&board(&Case { height, width, gap: part * height, is_inner, is_chain }));
                    match found {
                        Some((h, _, e, n)) => print!("  gap {part} h: {:.0} (echo {:.0}, beside {:.0})", h * 1e3, e * 1e3, n * 1e3),
                        None => print!("  gap {part} h: none"),
                    }
                }
                println!();
            }
        }
    }
}
