//! Writes a board that shows the bodies that `ecad-casing` makes, on footprints made from the same
//! dimensions: `cargo run -p ecad-space --example bodies -- BOARD.kicad_pcb [NAME]`

use ecad_package::{Density, Form};
use std::collections::HashMap;

struct Shown {
    name: &'static str,
    form: Form,
    package: &'static str,
    /// As a person types them from the datasheet.
    answers: &'static [(&'static str, &'static str)],
    marking: &'static str,
    at: [f64; 2],
}

const ALL: [Shown; 8] = [
    Shown {
        name: "soic",
        form: Form::TwoSides,
        package: "SOIC",
        answers: &[("body", "3.9x4.9"), ("span", "6"), ("lead", "0.7"), ("width", "0.42"), ("pitch", "1.27"), ("pins", "8"), ("height", "1.75"), ("gap", "0.15"), ("thick", "0.21")],
        marking: "LM358\\n2652",
        at: [-9.0, -1.0],
    },
    Shown {
        name: "lqfp",
        form: Form::FourSides,
        package: "LQFP",
        answers: &[("body", "7x7"), ("span", "9"), ("lead", "0.6"), ("width", "0.22"), ("pitch", "0.5"), ("pins", "48"), ("height", "1.5"), ("gap", "0.1"), ("thick", "0.14")],
        marking: "STM32F103\\nC8T6\\n2652",
        at: [1.0, -1.0],
    },
    Shown {
        name: "qfn",
        form: Form::NoLeadFour,
        package: "QFN",
        answers: &[("body", "5x5"), ("lead", "0.4"), ("width", "0.25"), ("pitch", "0.5"), ("pins", "32"), ("pad", "3.45x3.45"), ("height", "0.85")],
        marking: "ESP32\\nC3\\n2652",
        at: [10.5, -1.0],
    },
    Shown {
        name: "sot",
        form: Form::TwoSides,
        package: "SOT-23",
        answers: &[("body", "1.6x2.9"), ("span", "2.8"), ("lead", "0.45"), ("width", "0.4"), ("pitch", "0.95"), ("pins", "5"), ("without", "5"), ("height", "1.15"), ("gap", "0.05"), ("thick", "0.15")],
        marking: "A2K",
        at: [-9.0, 5.5],
    },
    Shown {
        name: "resistor",
        form: Form::Chip,
        package: "R",
        answers: &[("length", "1.6"), ("across", "0.8"), ("contact", "0.3"), ("height", "0.45")],
        marking: "103",
        at: [-5.0, 5.5],
    },
    Shown {
        name: "capacitor",
        form: Form::Chip,
        package: "C",
        answers: &[("length", "1.6"), ("across", "0.8"), ("contact", "0.35"), ("height", "0.8")],
        marking: "",
        at: [-1.5, 5.5],
    },
    Shown {
        name: "dip",
        form: Form::Through,
        package: "DIP",
        answers: &[("body", "6.35x9.8"), ("between", "7.62"), ("lead", "0.52"), ("pitch", "2.54"), ("pins", "8"), ("height", "4")],
        marking: "NE555P\\n2652",
        at: [-12.0, 10.5],
    },
    Shown {
        name: "header",
        form: Form::Header,
        package: "Header",
        answers: &[("lead", "0.9"), ("pitch", "2.54"), ("pins", "2x5"), ("height", "8.5")],
        marking: "",
        at: [2.0, 9.0],
    },
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let file = args.first().ok_or("BOARD.kicad_pcb [NAME]")?;
    let mut out = String::from(
        "(kicad_pcb (version 20240108) (generator \"ecad\") (general (thickness 1.6)) (layers \
         (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (34 \"B.Paste\" user) (35 \"F.Paste\" user) \
         (36 \"B.SilkS\" user) (37 \"F.SilkS\" user) (38 \"B.Mask\" user) (39 \"F.Mask\" user) \
         (44 \"Edge.Cuts\" user) (46 \"B.CrtYd\" user) (47 \"F.CrtYd\" user) (48 \"B.Fab\" user) \
         (49 \"F.Fab\" user))\n",
    );
    for s in ALL.iter().filter(|s| args.get(1).is_none_or(|a| a == s.name)) {
        let answers: HashMap<&str, &str> = s.answers.iter().copied().collect();
        for key in answers.keys() {
            if !s.form.fields().iter().any(|f| f.key == *key) {
                let all: Vec<_> = s.form.fields().iter().map(|f| f.key).collect();
                return Err(format!("{}: {key} is not one of {all:?}", s.name).into());
            }
        }
        let get = |key: &str| answers.get(key).copied().unwrap_or("");
        let made = ecad_casing::footprint(s.form, s.package, Density::default(), get)?;
        let [x, y] = if args.len() > 1 { [0.0; 2] } else { s.at };
        let place = format!(
            "(layer \"F.Cu\") (at {x} {y}) \
             (property \"Marking\" \"{}\" (at 0 0 0) (layer \"F.Fab\") (hide yes))",
            s.marking
        );
        out += &made.text.replacen("(layer \"F.Cu\")", &place, 1).replace("REF**", "");
        out.push('\n');
    }
    let [w, h] = if args.len() > 1 { [6.0, 5.0] } else { [15.0, 21.0] };
    out += &format!("(gr_rect (start -{w} -8.5) (end {w} {h}) (stroke (width 0.1) (type solid)) (layer \"Edge.Cuts\")))\n");
    std::fs::write(file, out)?;
    Ok(())
}
