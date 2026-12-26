//! Commands from A controller to four memory chips: what the gap between the lines and a branch to one of the
//! chips do to them. `commands` prints the worst eye for each. The room that `ecad-classes` asks for between
//! such lines comes from here.

use ecad_advice::Advisor;
use ecad_board::Board;
use ecad_channel::Eyes;
use ecad_rules::{NoShapes, Rules};

/// Between F.Cu or In2.Cu and the next plane, in millimetres.
const HEIGHTS: [f64; 2] = [0.1, 0.2];
/// Gaps, as parts of that height.
const GAPS: [f64; 6] = [0.75, 1.0, 1.5, 2.0, 3.0, 5.0];
/// Lengths of the branch, in millimetres.
const BRANCHES: [f64; 6] = [0.0, 2.0, 6.0, 12.0, 25.0, 50.0];
const LINES: usize = 7;

pub struct Case {
    pub chip: &'static str,
    pub height: f64,
    pub width: f64,
    pub gap: f64,
    pub is_inner: bool,
    /// How far from the way of the others the first chip lies.
    pub branch: f64,
    /// All resistors in two cases of four.
    pub is_pack: bool,
}

pub fn board(c: &Case) -> Board {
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
    parts += &part("Package_BGA:BGA", "U9", "FPGA", 90.0, &lines(|i| format!("P{i}")).collect::<Vec<_>>());
    for (k, x) in [90.0 + c.branch, 78.0, 66.0, 54.0].into_iter().enumerate() {
        let mut pads: Vec<_> = lines(|i| format!("A{i}")).collect();
        let act = if c.chip.starts_with("MT40") { "~{ACT}" } else { "~{RAS}" };
        let more = ["CK", "DQ0", "DQ1", "DQ2", "DQ3", "DQS", "~{CS}", act, "~{RESET}", "ODT"];
        pads.extend(more.iter().zip(0..).map(|(p, j)| (45.0 + f64::from(j), format!("/x{k}{j}"), (*p).to_owned())));
        parts += &part("Package_BGA:BGA", &format!("U{}", k + 1), c.chip, x, &pads);
    }
    for i in 0..LINES {
        if !c.is_pack {
            // The other pad lies apart.
            let r = [(at(i), format!("/A{i}"), String::new()), (50.0, "VTT".to_owned(), String::new())];
            parts += &part("Resistor_SMD:R_0402", &format!("R{i}"), "50", 48.0, &r);
        }
        parts += &format!(
            r#"(segment (start 48 {y}) (end {} {y}) (width {}) (layer "{layer}") (net "/A{i}"))"#,
            90.0 + c.branch,
            c.width,
            y = at(i)
        );
    }
    if c.is_pack {
        for (k, lines) in [0..4, 4..LINES + 1].into_iter().enumerate() {
            // Pads 1 to 4 along one side, and 8 to 5 along the other.
            let pad = |number: usize, x: f64, i: usize, net: &str| {
                format!(r#"(pad "{number}" smd rect (at {x} {}) (size 0.05 0.05) (layers "{layer}") (net "{net}"))"#, at(i))
            };
            let first = lines.start;
            let pads: String = lines
                .flat_map(|i| {
                    let net = if i < LINES { format!("/A{i}") } else { "VTT".to_owned() };
                    [pad(i - first + 1, 0.0, i, &net), pad(8 - (i - first), -0.8, i, "VTT")]
                })
                .collect();
            parts += &format!(
                r#"(footprint "Resistor_SMD:R_Array_Convex_4x0402" (layer "F.Cu") (at 48 0) (property "Reference" "RN{k}" (at 0 0) (layer "F.SilkS"))
                (property "Value" "50" (at 0 0) (layer "F.Fab")) {pads})"#
            );
        }
    }
    let ends = [(50.0, "VTT".to_owned(), String::new()), (51.0, "GND".to_owned(), String::new())];
    parts += &part("Capacitor_SMD:C_0402", "C1", "100n", 46.0, &ends);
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
pub fn worst(board: &Board) -> Option<(f64, f64, f64, f64)> {
    let advisor = Advisor::new(board, &Rules::load(board, &NoShapes));
    let eyes = Eyes::new(&advisor, board, |_| None);
    let sights = eyes.sights(|nets| nets.iter().any(|n| board.nets[n.0 as usize] == "/A3"));
    let sight = sights.iter().min_by(|a, b| a.height().total_cmp(&b.height()))?;
    Some((sight.height(), sight.eye.full, sight.eye.echoes, sight.eye.noise))
}

fn main() {
    for (chip, needs) in [("MT41K256M16", 300), ("MT40A512M16", 180)] {
    println!("{chip}: worst of the four chips, in mV; a receiver needs {needs}");
    for is_inner in [false, true] {
        for height in HEIGHTS {
            // About 50 ohms.
            let width = if is_inner { 1.0 * height } else { 1.7 * height };
            let row = |gap: f64, branch: f64| match worst(&board(&Case { chip, height, width, gap: gap * height, is_inner, branch, is_pack: false })) {
                Some((h, _, e, n)) => print!("  {:4.0} (echo {:.0}, beside {:.0})", h * 1e3, e * 1e3, n * 1e3),
                None => print!("  none"),
            };
            let place = if is_inner { "inside" } else { "outside" };
            print!("{place} {height} mm, gap");
            GAPS.iter().for_each(|&g| { print!(" {g} h:"); row(g, 0.0) });
            print!("\n{place} {height} mm, branch");
            BRANCHES.iter().for_each(|&b| { print!(" {b} mm:"); row(2.0, b) });
            println!();
        }
    }
    }
}
