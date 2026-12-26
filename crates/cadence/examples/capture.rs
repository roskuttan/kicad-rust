//! Says what is in files of OrCAD Capture.

use ecad_cadence::capture::Design;
use ecad_import::Compound;

fn main() {
    for path in std::env::args().skip(1) {
        let data = std::fs::read(&path).expect("a file");
        let Some(design) = Compound::read(&data).and_then(|f| Design::read(&f)) else {
            println!("{path}: not one of Capture's");
            continue;
        };
        let s = &design.settings;
        println!("{path}: version {}.{}, top {:?}", s.version.0, s.version.1, s.top);
        println!(
            "  {} symbols, {} packages",
            design.parts.symbols.len(),
            design.parts.packages.len()
        );
        for (i, f) in design.folders.iter().enumerate() {
            println!("  folder {:?}{}", f.name, if i == design.top { ", top" } else { "" });
            for p in &f.pages {
                println!(
                    "    {:?} {} {}x{}: {} wires, {} parts, {} blocks, {} ports, {} powers, {} links, {} entries, {} graphics, {} nets, {} bundles",
                    p.name,
                    p.size,
                    p.paper.width,
                    p.paper.height,
                    p.wires.len(),
                    p.parts.len(),
                    p.blocks.len(),
                    p.ports.len(),
                    p.powers.len(),
                    p.links.len(),
                    p.entries.len(),
                    p.graphics.len(),
                    p.nets.len(),
                    p.bundles.len()
                );
            }
        }
        for (path, lost) in &design.gaps {
            println!("  {lost} bytes lost in {path}");
        }
        if std::env::var_os("ALL").is_some() {
            println!("{design:#?}");
        }
    }
}
