//! Boards of four layers with a radio chip, a line, and an antenna.

const STACK: &str = r#"(stackup
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "prepreg") (thickness 0.2) (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "In1.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 2" (type "core") (thickness 1.1) (epsilon_r 4.4) (loss_tangent 0.02))
    (layer "In2.Cu" (type "copper") (thickness 0.0175))
    (layer "dielectric 3" (type "prepreg") (thickness 0.2) (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "B.Cu" (type "copper") (thickness 0.035)))"#;

/// The antenna of KiCad's library `RF_Antenna:Texas_SWRA117D_2.4GHz_Left`.
const INVERTED_F: &str = "-2.45 -2.51 -4.45 -2.51 -4.45 -5.15 -7.15 -5.15 -7.15 -2.51 -9.15 -2.51 -9.15 -5.15 -11.85 -5.15 \
    -11.85 -0.71 -11.35 -0.71 -11.35 -4.65 -9.65 -4.65 -9.65 -2.01 -6.65 -2.01 -6.65 -4.65 -4.95 -4.65 -4.95 -2.01 \
    -1.95 -2.01 -1.95 -4.65 -0.25 -4.65 -0.25 0.25 0.25 0.25 0.25 -4.65 1.65 -4.65 1.65 0.25 2.55 0.25 2.55 -5.15 -2.45 -5.15";

fn points(numbers: &str) -> String {
    let all: Vec<&str> = numbers.split_whitespace().collect();
    all.chunks(2).map(|p| format!("(xy {} {})", p[0], p[1])).collect()
}

pub enum Kind {
    /// Drawn as a footprint.
    Part,
    /// A quarter of a wave of track.
    Tracks,
    /// Something to buy.
    Bought,
}

/// A board of `size` with its ground from `y` = 7 mm on, and more on it.
pub fn board(size: [f64; 2], kind: Kind, more: &str) -> String {
    let [w, h] = size;
    let x = w / 2.0 + 5.0;
    let whole = format!("0.5 6.8 {} 6.8 {} {} 0.5 {}", w - 0.5, w - 0.5, h - 0.5, h - 0.5);
    let left = format!("0.5 6.8 {} 6.8 {} 25 0.5 25", x - 0.45, x - 0.45);
    let right = format!("{} 6.8 {} 6.8 {} 25 {} 25", x + 0.45, w - 0.5, w - 0.5, x + 0.45);
    let low = format!("0.5 24.9 {} 24.9 {} {} 0.5 {}", w - 0.5, w - 0.5, h - 0.5, h - 0.5);
    let zone = |layer: &str, fills: &[&str]| {
        let fills: String = fills
            .iter()
            .map(|f| format!(r#"(filled_polygon (layer "{layer}") (pts {}))"#, points(f)))
            .collect();
        format!(
            r#"(zone (net "GND") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
            (fill yes) (polygon (pts {})) {fills})"#,
            points(&whole)
        )
    };
    let property = |name: &str, value: &str| {
        format!(r#"(property "Reference" "{name}" (at 0 0) (layer "F.SilkS")) (property "Value" "{value}" (at 0 0) (layer "F.Fab"))"#)
    };
    let track = |x0: f64, y0: f64, x1: f64, y1: f64, width: f64| {
        format!(r#"(segment (start {x0} {y0}) (end {x1} {y1}) (width {width}) (layer "F.Cu") (net "/ANT"))"#)
    };
    let antenna = match kind {
        Kind::Part => format!(
            r#"(footprint "RF_Antenna:Texas_SWRA117D_2.4GHz_Left" (layer "F.Cu") (at {x} 7) {}
            (net_tie_pad_groups "1,2")
            (fp_poly (pts {}) (stroke (width 0) (type solid)) (fill yes) (layer "F.Cu"))
            (pad "1" connect rect (at 0 0) (size 0.5 0.5) (layers "F.Cu") (net "/ANT"))
            (pad "2" thru_hole rect (at 2.1 0) (size 0.9 0.5) (drill 0.3) (layers "*.Cu") (net "GND")))"#,
            property("AE1", "Antenna"),
            points(INVERTED_F),
        ),
        // Upwards, and then along the upper edge.
        Kind::Tracks => track(x, 7.0, x, 2.0, 0.5) + &track(x, 2.0, x - 20.0, 2.0, 0.5),
        Kind::Bought => format!(
            r#"(footprint "RF_Antenna:Johanson_2450AT18x100" (layer "F.Cu") (at {x} 6.6) {}
            (pad "1" smd rect (at 0 0) (size 0.8 1.2) (layers "F.Cu") (net "/ANT"))
            (pad "2" smd rect (at -3 0) (size 0.8 1.2) (layers "F.Cu") (net "")))"#,
            property("AE1", "2450AT18A100"),
        ),
    };
    let mut vias = String::new();
    let mut via = |x: f64, y: f64| {
        vias += &format!(r#"(via (at {x} {y}) (size 0.5) (drill 0.25) (layers "F.Cu" "B.Cu") (net "GND"))"#);
    };
    for i in 0..((w - 2.0) / 2.0) as usize {
        for j in 0..((h - 9.0) / 2.0) as usize {
            let at = [1.5 + 2.0 * i as f64, 7.5 + 2.0 * j as f64];
            if (at[0] - x).abs() > 0.8 {
                via(at[0], at[1]);
            }
        }
    }
    format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
        (setup {STACK})
        (gr_rect (start 0 0) (end {w} {h}) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {antenna}
        (footprint "Package_DFN:QFN-32" (layer "F.Cu") (at {x} 18) {}
            (pad "1" smd rect (at 0 0) (size 0.3 0.6) (layers "F.Cu") (net "/ANT") (pinfunction "ANT") (pintype "bidirectional"))
            (pad "2" smd rect (at 2 2) (size 0.3 0.6) (layers "F.Cu") (net "GND") (pinfunction "GND") (pintype "power_in"))
            (pad "3" smd rect (at -2 2) (size 0.3 0.6) (layers "F.Cu") (net "+3V3") (pinfunction "VDD") (pintype "power_in")))
        (footprint "Capacitor_SMD:C_0402_1005Metric" (layer "F.Cu") (at {x} 28) {}
            (pad "1" smd rect (at -0.5 0) (size 0.5 0.6) (layers "F.Cu") (net "+3V3") (pintype "passive"))
            (pad "2" smd rect (at 0.5 0) (size 0.5 0.6) (layers "F.Cu") (net "GND") (pintype "passive")))
        {}
        {vias}{}{}{}{}{more})"#,
        property("U1", "nRF52840"),
        property("C1", "100n"),
        track(x, 18.0, x, 7.0, 0.35),
        zone("F.Cu", &[&left, &right, &low]),
        zone("In1.Cu", &[&whole]),
        zone("In2.Cu", &[&whole]),
        zone("B.Cu", &[&whole]),
    )
}

/// The meandered antenna that Cypress built and measured on 26 by 20 mm (AN91445, figures 10 and 15). Its
/// best match was at 2.335 GHz. Sizes in the drawing are in mils, and those of the board are taken off the
/// photograph.
pub fn measured() -> String {
    let (w, h, x, edge) = (26.0, 20.0, 11.5, 7.5);
    let mil = |v: f64| v * 0.0254;
    let rectangles = [
        [0, 0, 20, 280], [0, 260, 65, 280], [45, 110, 65, 280], [45, 110, 110, 130], [90, 110, 110, 280],
        [90, 260, 155, 280], [135, 110, 155, 280], [135, 110, 200, 130], [180, 110, 200, 280], [180, 260, 245, 280],
        [225, 110, 245, 280], [225, 110, 290, 130], [20, 30, 293, 50], [270, 110, 290, 280], [270, 260, 435, 280],
    ];
    let shapes: String = rectangles
        .iter()
        .map(|r| {
            let [a, b, c, d] = r.map(|v| mil(f64::from(v)));
            format!(
                r#"(fp_poly (pts (xy {a} {}) (xy {c} {}) (xy {c} {}) (xy {a} {})) (stroke (width 0) (type solid)) (fill yes) (layer "F.Cu"))"#,
                -b, -b, -d, -d
            )
        })
        .collect();
    // The line in the ground of the front, with 12 mils on both sides.
    let middle = x + mil(10.0);
    let (a, b) = (middle - mil(32.5 + 12.0), middle + mil(32.5 + 12.0));
    let end = edge + mil(200.0);
    let corner = x + mil(62.0);
    let zone = |layer: &str, fills: &[String]| {
        let fills: String =
            fills.iter().map(|f| format!(r#"(filled_polygon (layer "{layer}") (pts {}))"#, points(f))).collect();
        format!(
            r#"(zone (net "GND") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
            (fill yes) (polygon (pts {})) {fills})"#,
            points(&format!("0 0 {w} 0 {w} {h} 0 {h}"))
        )
    };
    let box_of = |x0: f64, y0: f64, x1: f64, y1: f64| format!("{x0} {y0} {x1} {y0} {x1} {y1} {x0} {y1}");
    let front = [box_of(0.0, edge, a, h), box_of(b, edge, w, h), box_of(a - 0.1, end + 1.6, b + 0.1, h)];
    let back = [box_of(0.0, edge, w, h), box_of(corner, edge - mil(60.0), w, edge + 0.1)];
    let mut vias = String::new();
    let mut via = |x: f64, y: f64| {
        vias += &format!(r#"(via (at {x} {y}) (size 0.5) (drill 0.25) (layers "F.Cu" "B.Cu") (net "GND"))"#);
    };
    // The way to ground of the antenna, and those that keep the two sides together.
    via(x + mil(283.0), edge - mil(40.0));
    for i in 0..24 {
        let at = 0.7 + f64::from(i) * 1.07;
        if at < a - 0.35 || at > b + 0.35 {
            for y in [0.45, 2.5, 4.5, 6.6, 8.6, 10.6] {
                via(at, edge + y);
            }
        }
    }
    format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
        (setup (stackup
            (layer "F.Cu" (type "copper") (thickness 0.035))
            (layer "dielectric 1" (type "core") (thickness 1.5) (epsilon_r 4.3) (loss_tangent 0.02))
            (layer "B.Cu" (type "copper") (thickness 0.035))))
        (gr_rect (start 0 0) (end {w} {h}) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        (footprint "RF_Antenna:Cypress_MIFA" (layer "F.Cu") (at {x} {edge})
            (property "Reference" "AE1" (at 0 0) (layer "F.SilkS")) (property "Value" "2.4 GHz" (at 0 0) (layer "F.Fab"))
            {shapes}
            (pad "1" connect rect (at {} 0) (size 0.508 0.5) (layers "F.Cu") (net "/ANT")))
        (footprint "Package_DFN:QFN-32" (layer "F.Cu") (at {middle} {end})
            (property "Reference" "U1" (at 0 0) (layer "F.SilkS")) (property "Value" "CYBL10162" (at 0 0) (layer "F.Fab"))
            (pad "1" smd rect (at 0 0) (size 0.3 0.6) (layers "F.Cu") (net "/ANT") (pinfunction "ANT") (pintype "bidirectional"))
            (pad "2" smd rect (at 3 1) (size 0.3 0.6) (layers "F.Cu") (net "GND") (pinfunction "GND") (pintype "power_in"))
            (pad "3" smd rect (at -3 1) (size 0.3 0.6) (layers "F.Cu") (net "GND") (pinfunction "GND") (pintype "power_in")))
        (segment (start {middle} {end}) (end {middle} {}) (width {}) (layer "F.Cu") (net "/ANT"))
        {vias}{}{})"#,
        mil(10.0),
        edge + 0.4,
        mil(65.0),
        zone("F.Cu", &front),
        zone("B.Cu", &back),
    )
}
