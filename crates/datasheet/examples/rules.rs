//! Lines on a page: `rules FILE.pdf PAGE`

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let pages = ecad_datasheet::read(std::fs::read(args.first().ok_or("FILE.pdf PAGE")?)?)?;
    let page = &pages[args.get(1).ok_or("PAGE")?.parse::<usize>()? - 1];
    for (what, all) in [("across", &page.across), ("down", &page.down)] {
        for r in all {
            println!("{what} at {:.1} from {:.1} to {:.1}", r.at, r.from, r.to);
        }
    }
    Ok(())
}
