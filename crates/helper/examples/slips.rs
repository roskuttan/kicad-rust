//! Mistakes in finished designs: `slips FILE.kicad_sch...`. As the designs work, most of what this
//! finds there is a false alarm.

use ecad_helper::join::slips;
use ecad_schematic::{Design, Nets};

fn main() {
    for f in std::env::args().skip(1) {
        let Ok(design) = Design::load(f.as_ref()) else { continue };
        println!("design\t{f}\t{}", design.parts.len());
        for s in slips(&design, &Nets::new(&design)) {
            println!("{}\t{f}\t{}", s.kind.key(), s.message);
        }
    }
}
