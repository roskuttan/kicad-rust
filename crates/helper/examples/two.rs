//! A page with chips next to each other and nothing connected, for trying to join them:
//! `two OUT.kicad_sch LIBRARY:NAME...`

use ecad_geom::pt;
use ecad_schematic::{Design, Renumber};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::fs::write(
        &args[0],
        "(kicad_sch (version 20250114) (generator \"ecad\") (uuid \"10000000-0000-0000-0000-000000000000\") (paper \"A3\") (lib_symbols))",
    )
    .unwrap();
    let mut design = Design::load(args[0].as_ref()).unwrap();
    let libraries = ecad_library::Libraries::for_project(".".as_ref());
    design
        .edit_all("Add", |all| {
            for (i, id) in args[1..].iter().enumerate() {
                let doc = libraries.symbol(id).unwrap().doc;
                let at = pt(101_600_000 + 88_900_000 * i as i32, 127_000_000);
                let node = all.page(0).add_symbol(&doc, id, at, 1)?;
                all.number_symbols(0, &[node], Renumber::New)?;
                ecad_scene::place_fields(all, 0, &[node], false)?;
            }
            Ok(())
        })
        .unwrap();
    std::fs::write(&args[0], design.pages[0].1.doc.write(Default::default())).unwrap();
}
