//! Shows the lines of the kind `1. Gate` in data sheets: `legend FILE.pdf...`

fn main() {
    for f in std::env::args().skip(1) {
        let pages = std::fs::read(&f).ok().and_then(|d| ecad_datasheet::read(d).ok());
        println!("{f}");
        for (i, page) in pages.unwrap_or_default().iter().enumerate() {
            for line in ecad_datasheet::legend::show(page) {
                println!("   page {}: {line}", i + 1);
            }
        }
    }
}
