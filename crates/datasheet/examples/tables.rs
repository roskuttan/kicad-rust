//! Shows the tables on a page: `cargo run -p ecad-datasheet --example tables -- FILE.pdf PAGE`

use ecad_datasheet::table::{loose, ruled, text_of};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let pages = ecad_datasheet::read(std::fs::read(args.first().ok_or("FILE.pdf PAGE")?)?)?;
    let only = args.get(1).and_then(|p| p.parse::<usize>().ok());
    for (i, page) in pages.iter().enumerate().filter(|(i, _)| only.is_none_or(|o| o == i + 1)) {
        for (kind, tables) in [("ruled", ruled(page, i + 1)), ("loose", loose(page, i + 1))] {
            for t in tables {
                println!("== page {} {kind} {:.0?}", i + 1, t.area);
                for row in &t.rows {
                    let cells: Vec<String> = row.iter().map(|c| text_of(c)).collect();
                    println!("{}", cells.join(" | "));
                }
            }
        }
    }
    Ok(())
}
