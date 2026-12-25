//! Joins chips of a design over every interface that has free pins, a few on each page, and saves
//! it: `connect FOLDER FILE.kicad_sch...`. Prints the pins that are now connected, for checking them
//! in another program.

use ecad_helper::join::{connect, links};
use ecad_helper::view::View;
use ecad_schematic::{Design, Nets};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    for f in &args[1..] {
        let root = Path::new(f);
        let mut design = Design::load(root).unwrap();
        let name = root.file_stem().unwrap().to_string_lossy().into_owned();
        let chips: Vec<usize> =
            View::of(&design, &Nets::new(&design)).chips.iter().map(|c| c.part).collect();
        let (mut done, mut tried) = (0, 0);
        'all: for (i, a) in chips.iter().enumerate() {
            for b in &chips[i + 1..] {
                let nets = Nets::new(&design);
                let Some(link) = links(&design, &nets, *a, *b).into_iter().find(|l| !l.is_there())
                else {
                    continue;
                };
                tried += 1;
                match connect(&mut design, &link) {
                    Ok(()) => {
                        done += 1;
                        for w in &link.wires {
                            println!(
                                "pair\t{name}\t{}\t{}\t{}\t{}\t{}",
                                w.from.reference,
                                w.from.number,
                                w.to.reference,
                                w.to.number,
                                link.name
                            );
                        }
                    }
                    Err(e) => println!(
                        "error\t{name}\t{} {} {}: {e}",
                        link.name, link.wires[0].from.reference, link.wires[0].to.reference
                    ),
                }
                if tried >= 12 {
                    break 'all;
                }
            }
        }
        eprintln!("{name}: {done} of {tried}");
        let from = root.parent().unwrap();
        for (path, page) in &design.pages {
            let to = Path::new(&args[0])
                .join(&name)
                .join(path.strip_prefix(from).unwrap_or(path.file_name().unwrap().as_ref()));
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(&to, page.doc.write(Default::default())).unwrap();
        }
    }
}
