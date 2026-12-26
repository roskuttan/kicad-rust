//! Shows the numbers at the arrows of a page: `labels FILE.pdf PAGE`

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, page] = &args[..] else { return Err("FILE.pdf PAGE".into()) };
    let pages = ecad_datasheet::read(std::fs::read(file)?)?;
    let page = pages.get(page.parse::<usize>()? - 1).ok_or("no such page")?;
    ecad_datasheet::labels::show(page).iter().for_each(|l| println!("{l}"));
    Ok(())
}
