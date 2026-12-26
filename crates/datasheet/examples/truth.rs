//! What the tables of functions say about pins: `truth FILE.pdf...`

fn main() {
    for f in std::env::args().skip(1) {
        let Some(pages) = std::fs::read(&f).ok().and_then(|d| ecad_datasheet::read(d).ok()) else {
            continue;
        };
        println!("{f}");
        for t in ecad_datasheet::truth::read(&pages) {
            println!("  {} {:?} page {}", t.kind, t.names, t.page);
        }
    }
}
