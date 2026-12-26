//! Shows the parts in data sheets: `parts [all] FILE.pdf...`

use ecad_datasheet::part::{Sure, read};

fn main() {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let all = files.first().is_some_and(|f| f == "all");
    if all {
        files.remove(0);
    }
    for f in files {
        let name = f.rsplit('/').next().unwrap_or(&f).to_owned();
        let pages = std::fs::read(&f).ok().and_then(|d| ecad_datasheet::read(d).ok());
        let Some(pages) = pages else {
            println!("{name}: can't be read");
            continue;
        };
        let parts = read(&pages);
        if parts.is_empty() {
            println!("{name}: nothing");
        }
        for p in &parts {
            let count = |s: fn(&Sure) -> bool| p.pins.iter().filter(|p| s(&p.1)).count();
            println!(
                "{name}: [{}] {} pins {:?}, both {}, named {}, table {}, drawing {}, differ {}, page {:?}",
                p.package,
                p.pins.len(),
                p.sides,
                count(|s| *s == Sure::Both),
                count(|s| *s == Sure::Named),
                count(|s| *s == Sure::OnlyTable),
                count(|s| *s == Sure::OnlyDrawing),
                count(|s| matches!(s, Sure::Differ(_))),
                p.pages,
            );
            if let Some(inside) = p.inside {
                let pins: Vec<&str> = p.pins.iter().map(|p| p.0.name.as_str()).collect();
                println!("   {inside:?}: {}", pins.join(" "));
            }
            for (pin, sure) in p.pins.iter().filter(|p| all || matches!(p.1, Sure::Differ(_))) {
                let others = pin.alternates.join(" ");
                println!(
                    "   {:>4} {} [{others}] {} {sure:?}",
                    pin.number,
                    pin.name,
                    pin.kind.in_file()
                );
            }
        }
    }
}
