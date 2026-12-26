//! Shows the pins that are found: `cargo run -p ecad-datasheet --example pins -- [all|rows] FILE.pdf...`

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let rows = files.first().is_some_and(|f| f == "rows");
    let all = rows || files.first().is_some_and(|f| f == "all");
    if all {
        files.remove(0);
    }
    for file in files {
        let name = file.rsplit('/').next().unwrap_or(&file);
        let pages = match std::fs::read(&file)
            .map_err(|e| e.to_string())
            .and_then(|d| ecad_datasheet::read(d).map_err(|e| e.to_string()))
        {
            Ok(p) => p,
            Err(e) => {
                println!("{name}: {e}");
                continue;
            }
        };
        if rows {
            for (i, p) in pages.iter().enumerate() {
                ecad_datasheet::pinout::show(p)
                    .iter()
                    .for_each(|r| println!("  page {}: {r}", i + 1));
            }
            continue;
        }
        let (lists, _) = ecad_datasheet::pins::read(&pages);
        let unknown: usize = pages.iter().map(|p| p.unknown).sum();
        println!("{name}: {} pages, {} lists, {unknown} unknown letters", pages.len(), lists.len());
        let drawn: Vec<_> = pages
            .iter()
            .enumerate()
            .flat_map(|(i, p)| ecad_datasheet::pinout::all(p, i + 1))
            .collect();
        for d in &drawn {
            let best = lists.iter().map(|l| ecad_datasheet::pinout::agree(l, d)).max();
            println!(
                "  drawing page {}: {} pins {:?}, same {best:?} [{}]",
                d.page,
                d.pins.len(),
                d.sides,
                d.title
            );
            if all {
                println!("    {:?}", d.pins);
            }
        }
        for l in lists {
            let whole = if l.is_whole() { "whole" } else { "NOT WHOLE" };
            println!("  [{}] pages {:?}: {} pins, {whole}", l.heading, l.pages, l.pins.len());
            for p in l.pins.iter().take(if all { 9999 } else { 0 }) {
                let about: String = p.about.chars().take(60).collect();
                println!("    {} = {} {:?} ({}) {about}", p.number, p.name, p.others, p.kind);
            }
        }
    }
    Ok(())
}
