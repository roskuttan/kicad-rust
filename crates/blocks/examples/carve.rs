//! Makes blocks out of chips with the small parts around them, a few in each design, and saves it:
//! `carve FOLDER FILE.kicad_sch...`. With the variable `AGAIN` it also uses each block once more,
//! and one from a shelf. For checking what is connected in another program.

use ecad_blocks::{Shelf, make, put};
use ecad_geom::MM;
use ecad_schematic::Design;
use std::collections::BTreeMap;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut total = [0; 2];
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for f in &args[1..] {
        let root = Path::new(f);
        let mut design = Design::load(root).unwrap();
        let name = root.file_stem().unwrap().to_string_lossy().into_owned();
        let pins = |d: &Design, p: usize| d.pins(&d.parts[p]).count();
        let mut chips: Vec<String> = (0..design.parts.len())
            .filter(|p| !design.is_virtual(*p) && pins(&design, *p) >= 5)
            .map(|p| design.parts[p].reference.clone())
            .collect();
        chips.dedup();
        let (mut done, mut tried) = (0, 0);
        for (k, chip) in chips.iter().enumerate() {
            if tried >= 12 {
                break;
            }
            let Some(part) = design.parts.iter().position(|p| p.reference == *chip) else {
                continue;
            };
            let sheet = design.parts[part].sheet;
            let at = design.symbol(&design.parts[part]).at;
            // Every third is cut out more tightly, every third takes others along.
            let (reach, most) = [(30, 3), (12, 3), (50, 40)][k % 3];
            let near = |p: &usize| {
                let to = design.symbol(&design.parts[*p]).at - at;
                *p == part
                    || (pins(&design, *p) <= most
                        && !design.is_virtual(*p)
                        && to.vec().length() <= f64::from(reach * MM))
            };
            let chosen: Vec<_> = (design.sheets[sheet].parts.clone())
                .filter(near)
                .map(|p| design.symbol(&design.parts[p]).node)
                .collect();
            tried += 1;
            let title = format!("Block {k} {chip}");
            match make(&mut design, sheet, &chosen, &title) {
                Ok(made) => {
                    done += 1;
                    if std::env::var_os("AGAIN").is_some() {
                        let sheet = design.sheets.iter().position(|s| s.page == made.changed[0]);
                        let own = design.sheets.iter().position(|s| s.page == made.page).unwrap();
                        let shelf = Shelf::new(Path::new(&args[0]).join("shelf.kicad_blocks"));
                        let kept =
                            shelf.keep(&design, own, &format!("{name} {title}"), "", true).unwrap();
                        let count = |d: &Design| d.parts.len();
                        let inside = design.sheets[own].parts.len();
                        let (before, sheet) = (count(&design), sheet.unwrap());
                        match put(&mut design, sheet, made.page, &title, None) {
                            Ok(_) => assert!(count(&design) >= before + inside),
                            Err(e) => println!("{name}\t{title}\tagain: {e}"),
                        }
                        let mut other =
                            Design::load(Path::new("crates/blocks/tests/empty.kicad_sch")).unwrap();
                        for _ in 0..2 {
                            if let Err(e) = shelf.put(&mut other, 0, &kept, None) {
                                println!("{name}\t{title}\tshelf: {e}");
                            }
                        }
                        assert!(other.pages.len() <= design.pages.len() + 1);
                    }
                    if std::env::var_os("SHOW").is_some() {
                        println!(
                            "{name}\t{title}\t{} parts\t{:?}\t{:?}",
                            chosen.len(),
                            made.pins,
                            made.shared
                        );
                    }
                }
                Err(e) => {
                    *reasons.entry(e.to_string()).or_default() += 1;
                    println!("{name}\t{title}\t{} parts: {e}", chosen.len());
                }
            }
        }
        total[0] += done;
        total[1] += tried;
        eprintln!("{name}: {done} of {tried}");
        let from = root.parent().unwrap();
        for (path, page) in &design.pages {
            let to = Path::new(&args[0])
                .join(&name)
                .join(path.strip_prefix(from).unwrap_or(path.file_name().unwrap().as_ref()));
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(&to, page.doc.write(Default::default())).unwrap();
        }
        let project = root.with_extension("kicad_pro");
        if project.exists() {
            let to = Path::new(&args[0]).join(&name).join(project.file_name().unwrap());
            std::fs::copy(project, to).unwrap();
        }
    }
    println!("{} of {}: {reasons:?}", total[0], total[1]);
}
