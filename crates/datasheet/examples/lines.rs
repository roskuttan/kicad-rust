//! The lines and words of a part of a page: `lines FILE.pdf PAGE X0 Y0 X1 Y1`.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, page, area @ ..] = args.as_slice() else {
        return Err("FILE.pdf PAGE X0 Y0 X1 Y1".into());
    };
    let pages = ecad_datasheet::read(std::fs::read(file)?)?;
    let page = &pages[page.parse::<usize>()? - 1];
    let area: Vec<f64> = area.iter().map(|a| a.parse()).collect::<Result<_, _>>()?;
    let [x0, y0, x1, y1] = area[..] else { return Err("X0 Y0 X1 Y1".into()) };
    for (name, lines, a, b) in
        [("across", &page.across, [x0, x1], [y0, y1]), ("down", &page.down, [y0, y1], [x0, x1])]
    {
        for l in lines {
            if (b[0]..b[1]).contains(&l.at) && l.to > a[0] && l.from < a[1] {
                println!("{name} at {:.1} from {:.1} to {:.1}", l.at, l.from, l.to);
            }
        }
    }
    Ok(())
}
