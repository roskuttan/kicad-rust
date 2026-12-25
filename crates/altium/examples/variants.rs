//! Says how footprints with the same name differ.
use ecad_import::board::*;
fn main() {
    for path in std::env::args().skip(1) {
        let data = std::fs::read(&path).expect("a file");
        let file = ecad_altium::Compound::read(&data).expect("a compound file");
        let (doc, _) = ecad_altium::Document::read(&file).expect("a board");
        let board = ecad_altium::convert(&doc).board;
        let copper = &ecad_import::Sides::of(&board);
        let mut names: Vec<&str> = board.footprints.iter().map(|f| f.name.as_str()).collect();
        names.sort();
        names.dedup();
        for name in names {
            let all: Vec<&Footprint> = board.footprints.iter().filter(|f| f.name == name).collect();
            let a = all[0].for_library(copper);
            for b in &all[1..] {
                if !all[0].same_shape(b, copper) {
                    let c = b.for_library(copper);
                    println!(
                        "{name}: {} {:?} back {} / {} {:?} back {}",
                        all[0].reference(),
                        all[0].angle,
                        all[0].back,
                        b.reference(),
                        b.angle,
                        b.back
                    );
                    println!(
                        "   pads {} {} drawings {} {} zones {} {} texts {} {}",
                        a.pads.len(),
                        c.pads.len(),
                        a.drawings.len(),
                        c.drawings.len(),
                        a.zones.len(),
                        c.zones.len(),
                        a.texts.len(),
                        c.texts.len()
                    );
                    if let Some((p, q)) = a.pads.iter().zip(&c.pads).find(|(p, q)| {
                        p.position.distance(q.position) > 100.0
                            || p.number != q.number
                            || p.layers != q.layers
                            || p.mask_margin != q.mask_margin
                            || p.paste_margin != q.paste_margin
                            || p.copper != q.copper
                            || p.angle != q.angle
                    }) {
                        println!(
                            "   {:?}\n   {:?}",
                            (
                                &p.number,
                                p.position,
                                p.angle,
                                &p.copper,
                                p.mask_margin,
                                p.paste_margin
                            ),
                            (
                                &q.number,
                                q.position,
                                q.angle,
                                &q.copper,
                                q.mask_margin,
                                q.paste_margin
                            )
                        );
                    }
                    if let Some((p, q)) = a.drawings.iter().zip(&c.drawings).find(|(p, q)| {
                        !ecad_import::same_geometry(&p.geometry, &q.geometry)
                            || p.layers != q.layers
                            || p.width != q.width
                            || p.fill != q.fill
                    }) {
                        println!("   {p:?}\n   {q:?}");
                    }
                    break;
                }
            }
        }
    }
}
