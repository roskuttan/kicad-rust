//! Makes the parts in data sheets and says what is open: `make FILE.pdf...`

fn main() {
    let (mut all, mut whole, mut checked) = (0, 0, 0);
    for f in std::env::args().skip(1) {
        let name = f.rsplit('/').next().unwrap_or(&f).to_owned();
        let Some(pages) = std::fs::read(&f).ok().and_then(|d| ecad_datasheet::read(d).ok()) else {
            continue;
        };
        println!("{name}: {}", ecad_datasheet::make::names(&pages).join(", "));
        for r in ecad_datasheet::make::parts(&pages, ecad_package::Density::default()) {
            all += 1;
            whole += usize::from(r.footprint.is_some());
            checked += usize::from(r.open.is_empty());
            let footprint = r.footprint.as_ref().map_or("-", |f| &f.name);
            println!("  {} {} {footprint} pages {:?}", r.name, r.package, r.pages);
            r.open.iter().take(6).for_each(|o| println!("      {o}"));
        }
    }
    println!("{all} parts, {whole} with a footprint, {checked} with nothing open");
}
