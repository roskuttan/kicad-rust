//! Shows the electrical figures in data sheets: `figures FILE.pdf...`.

use ecad_datasheet::electrical::figures;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for f in std::env::args().skip(1) {
        let Ok(pages) = ecad_datasheet::read(std::fs::read(&f)?) else {
            println!("{f}: not readable");
            continue;
        };
        let name = f.rsplit('/').next().unwrap_or(&f);
        for g in figures(&pages) {
            let show = |v: Option<f64>| v.map_or("-".to_owned(), |v| format!("{v:.4e}"));
            println!(
                "{name}\t{}\t{:?}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}",
                g.page,
                g.kind,
                g.group,
                g.name,
                g.symbol,
                g.conditions,
                show(g.min),
                show(g.typical),
                show(g.max),
                g.unit
            );
        }
    }
    Ok(())
}
