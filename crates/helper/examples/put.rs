//! Adds what is missing around every chip, one after the other, and saves the designs:
//! `put -o FOLDER FILE.kicad_sch...`

use ecad_helper::{Helper, add};
use ecad_schematic::{Design, Nets};
use std::path::Path;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut take = |flag: &str| {
        let at = args.iter().position(|a| a == flag)?;
        args.remove(at);
        Some(args.remove(at))
    };
    let folder = take("-o").unwrap();
    for f in &args {
        let root = Path::new(f);
        let mut design = Design::load(root).unwrap();
        let start = std::time::Instant::now();
        let mut chips: Vec<String> = design.parts.iter().map(|p| p.reference.clone()).collect();
        chips.sort();
        chips.dedup();
        let nets = Nets::new(&design);
        let has: Vec<usize> =
            Helper::built_in().missing(&design, &nets, None).iter().map(|a| a.part).collect();
        chips.retain(|c| has.iter().any(|p| design.parts[*p].reference == *c));
        let (mut parts, mut errors, mut left) = (0, 0, 0);
        for c in &chips {
            let nets = Nets::new(&design);
            let units: Vec<usize> =
                (0..design.parts.len()).filter(|&p| design.parts[p].reference == *c).collect();
            let all = Helper::built_in().missing(&design, &nets, Some(&units));
            match add(&mut design, &all) {
                Ok(a) => {
                    parts += a.parts.len();
                    left += a.left.len();
                }
                Err(e) => {
                    errors += 1;
                    println!("  {c}: {e}");
                }
            }
        }
        let name = root.file_stem().unwrap().to_string_lossy();
        println!(
            "{name}: {} chips, {parts} parts, {left} left, {errors} errors, {:?}",
            chips.len(),
            start.elapsed()
        );
        let from = root.parent().unwrap();
        for (path, page) in &design.pages {
            let to = Path::new(&folder)
                .join(&*name)
                .join(path.strip_prefix(from).unwrap_or(path.file_name().unwrap().as_ref()));
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(&to, page.doc.write(Default::default())).unwrap();
        }
        if let Ok(p) = std::fs::read(root.with_extension("kicad_pro")) {
            std::fs::write(
                Path::new(&folder)
                    .join(&*name)
                    .join(root.with_extension("kicad_pro").file_name().unwrap()),
                p,
            )
            .unwrap();
        }
    }
}
