//! A page with one chip and nothing else, for trying the helper on it:
//! `bare LIBRARY NAME OUT.kicad_sch`

use ecad_geom::pt;
use ecad_schematic::{Design, Renumber};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::fs::write(
        &args[2],
        "(kicad_sch (version 20250114) (generator \"ecad\") (uuid \"10000000-0000-0000-0000-000000000000\") (paper \"A4\") (lib_symbols))",
    )
    .unwrap();
    let mut design = Design::load(args[2].as_ref()).unwrap();
    let libraries = ecad_library::Libraries::for_project(".".as_ref());
    let doc = libraries.symbol(&format!("{}:{}", args[0], args[1])).unwrap().doc;
    design
        .edit_all("Add", |all| {
            let id = format!("{}:{}", args[0], args[1]);
            let node = all.page(0).add_symbol(&doc, &id, pt(118_110_000, 88_900_000), 1)?;
            all.number_symbols(0, &[node], Renumber::New)?;
            ecad_scene::place_fields(all, 0, &[node], false)
        })
        .unwrap();
    std::fs::write(&args[2], design.pages[0].1.doc.write(Default::default())).unwrap();
}
