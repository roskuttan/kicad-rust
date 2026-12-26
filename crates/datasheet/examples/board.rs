//! Puts one of each footprint that data sheets give on a board, to look at them in 3D or to check
//! them with KiCad: `board BOARD.kicad_pcb FILE.pdf...`

use ecad_package::Density;
use std::fmt::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let file = args.next().ok_or("BOARD.kicad_pcb FILE.pdf...")?;
    let mut parts = Vec::new();
    for f in args {
        let Ok(pages) = ecad_datasheet::read(std::fs::read(&f)?) else { continue };
        for p in ecad_datasheet::make::parts(&pages, Density::default()) {
            let is_new = |f: &ecad_package::Made| {
                !parts.iter().any(|(_, g): &(String, ecad_package::Made)| g.name == f.name)
            };
            if let Some(f) = p.footprint.filter(is_new) {
                parts.push((p.name, f));
            }
        }
    }
    let room = |f: &ecad_package::Made| {
        let all = f.pads.iter().map(|p| p.1.at.1);
        all.clone().fold(f64::MIN, f64::max) - all.fold(f64::MAX, f64::min)
    };
    // The long ones first, so that rows are filled well.
    parts.sort_by(|a, b| room(&b.1).total_cmp(&room(&a.1)));
    let mut out = String::from(
        "(kicad_pcb (version 20240108) (generator \"ecad\") (general (thickness 1.6)) (layers \
         (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (34 \"B.Paste\" user) (35 \"F.Paste\" user) \
         (36 \"B.SilkS\" user) (37 \"F.SilkS\" user) (38 \"B.Mask\" user) (39 \"F.Mask\" user) \
         (44 \"Edge.Cuts\" user) (46 \"B.CrtYd\" user) (47 \"F.CrtYd\" user) (48 \"B.Fab\" user) \
         (49 \"F.Fab\" user))\n",
    );
    // Rows from the left to the right, as wide as they are high together.
    let (mut x, mut y, mut high, mut wide) = (0.0, 0.0, 0.0f64, 0.0f64);
    for (i, (name, f)) in parts.iter().enumerate() {
        let far = |v: f64| if v.is_finite() { v } else { 0.0 };
        let (mut a, mut b) = ([f64::MAX; 2], [f64::MIN; 2]);
        for (_, p) in &f.pads {
            a = [a[0].min(p.at.0 - p.size.0 / 2.0), a[1].min(p.at.1 - p.size.1 / 2.0)];
            b = [b[0].max(p.at.0 + p.size.0 / 2.0), b[1].max(p.at.1 + p.size.1 / 2.0)];
        }
        let (w, h) = (far(b[0] - a[0]) + 4.5, far(b[1] - a[1]) + 6.0);
        if x + w > 150.0 {
            (x, y, high) = (0.0, y + high, 0.0);
        }
        let at = [x + w / 2.0 - (a[0] + b[0]) / 2.0, y + h / 2.0 - (a[1] + b[1]) / 2.0];
        let place = format!(
            "(layer \"F.Cu\") (at {:.3} {:.3}) \
             (property \"Marking\" \"{name}\\n2652\" (at 0 0 0) (layer \"F.Fab\") (hide yes))",
            at[0], at[1]
        );
        out += &f
            .text
            .replacen("(layer \"F.Cu\")", &place, 1)
            .replace("REF**", &format!("U{}", i + 1));
        out.push('\n');
        x += w;
        high = high.max(h);
        wide = wide.max(x);
    }
    let _ = writeln!(
        out,
        "(gr_rect (start -2 -2) (end {:.3} {:.3}) (stroke (width 0.1) (type solid)) \
         (layer \"Edge.Cuts\")))",
        wide + 2.0,
        y + high + 2.0
    );
    std::fs::write(file, out)?;
    println!("{} footprints", parts.len());
    Ok(())
}
