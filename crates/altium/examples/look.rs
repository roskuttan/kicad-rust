//! Lists what is in Altium files.

fn main() {
    for path in std::env::args().skip(1) {
        let data = std::fs::read(&path).expect("a file");
        let Some(file) = ecad_altium::Compound::read(&data) else {
            println!("{path}: not a compound file");
            continue;
        };
        println!("== {path}");
        for s in file.streams() {
            print!("{}={} ", s.path, s.data.len());
        }
        println!();
        if let Some((d, dialect)) = ecad_altium::Document::read(&file) {
            println!(
                "{dialect:?}: components {} nets {} classes {} rules {} dimensions {} polygons {} arcs {} tracks {} vias {} pads {} fills {} texts {} regions {} shapes {} bodies {} models {} extended {} unions {}",
                d.components.len(),
                d.nets.len(),
                d.classes.len(),
                d.rules.len(),
                d.dimensions.len(),
                d.polygons.len(),
                d.arcs.len(),
                d.tracks.len(),
                d.vias.len(),
                d.pads.len(),
                d.fills.len(),
                d.texts.len(),
                d.regions.len(),
                d.shape_regions.len(),
                d.bodies.len(),
                d.models.len(),
                d.extended.len(),
                d.unions.len()
            );
            println!("damaged: {:?}", d.damaged);
        }
    }
}
