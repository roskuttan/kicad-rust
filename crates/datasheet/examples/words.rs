//! Shows what is on a page: `cargo run -p ecad-datasheet --example words -- FILE.pdf PAGE`

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let pages = ecad_datasheet::read(std::fs::read(args.first().ok_or("FILE.pdf PAGE")?)?)?;
    let Some(number) = args.get(1) else {
        for (i, p) in pages.iter().enumerate() {
            let (w, l) = (p.words.len(), p.across.len() + p.down.len());
            println!(
                "{}: {:?}, {w} words, {l} lines, {} unknown letters",
                i + 1,
                p.size,
                p.unknown
            );
        }
        return Ok(());
    };
    let page = &pages[number.parse::<usize>()? - 1];
    for w in &page.words {
        let r = w.area();
        let bar = if w.has_bar { " BAR" } else { "" };
        println!(
            "{:7.1} {:7.1} {:7.1} {:4.1} {} {}{bar}",
            r.x0, r.x1, w.base, w.size, w.turns, w.text
        );
    }
    Ok(())
}
