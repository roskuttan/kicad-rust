//! Shows the sizes of the packages in data sheets: `outlines FILE.pdf...`

fn main() {
    for f in std::env::args().skip(1) {
        let name = f.rsplit('/').next().unwrap_or(&f).to_owned();
        let Some(pages) = std::fs::read(&f).ok().and_then(|d| ecad_datasheet::read(d).ok()) else {
            continue;
        };
        for o in ecad_datasheet::outline::read(&pages) {
            println!(
                "{name} page {}: {} {} pins, {:?} [{}]",
                o.page, o.family, o.pins, o.form, o.title
            );
            let all: Vec<String> = o
                .sizes
                .keys()
                .map(|k| format!("{k} {}", o.answer(k).replace("0..", "..")))
                .collect();
            println!("    {}", all.join("; "));
            o.doubts.iter().for_each(|d| println!("    DOUBT {d}"));
        }
    }
}
