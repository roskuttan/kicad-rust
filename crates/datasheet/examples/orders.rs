//! Whether order numbers lead to the right package, by the list of the maker:
//! `orders LIST.tsv SHEET.pdf...`

use ecad_datasheet::make::{ordered, parts};
use ecad_datasheet::{outline, sold};
use ecad_package::Density;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let list = args.next().ok_or("LIST.tsv SHEET.pdf...")?;
    let list = sold::read(&std::fs::read_to_string(list)?);
    let (mut right, mut several, mut wrong, mut none) = (0, 0, 0, 0);
    for file in args {
        let sheet = file.rsplit('/').next().unwrap_or(&file).trim_end_matches(".pdf").to_owned();
        let Ok(pages) = ecad_datasheet::read(std::fs::read(&file)?) else { continue };
        let all = parts(&pages, Density::default());
        for s in list.iter().filter(|s| s.sheet == sheet && s.pins > 0) {
            let Some(kind) = outline::family(&s.kind) else { continue };
            let found = ordered(&pages, &s.order, all.clone());
            let is_it = |p: &&ecad_datasheet::make::Ready| {
                let pins = p.pins.iter().filter(|p| p.number != "EP").count();
                pins == s.pins as usize || pins == s.pins as usize + 1
            };
            let about = |p: &ecad_datasheet::make::Ready| {
                format!("{} with {} pins", p.package, p.pins.len())
            };
            let of: Vec<String> = found.iter().map(about).collect();
            match (found.len(), found.iter().filter(is_it).count()) {
                (0, _) => {
                    none += 1;
                    let mut names: Vec<&str> = all.iter().map(|p| p.name.as_str()).collect();
                    names.dedup();
                    println!("{sheet}: no {} among {}", s.order, names.join(" "));
                }
                (1, 1) => right += 1,
                (_, 0) => {
                    wrong += 1;
                    println!(
                        "{sheet}: {} is {}-{}, not {}",
                        s.order,
                        kind.0,
                        s.pins,
                        of.join(", ")
                    );
                }
                _ => several += 1,
            }
        }
    }
    println!("{right} right, {several} among several, {wrong} wrong, {none} not found");
    Ok(())
}
