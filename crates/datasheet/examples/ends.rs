//! The order numbers that a sheet lists, with the codes of their packages: `ends FILE.pdf...`

fn main() {
    for f in std::env::args().skip(1) {
        let Some(pages) = std::fs::read(&f).ok().and_then(|d| ecad_datasheet::read(d).ok()) else {
            continue;
        };
        println!("{}", f.rsplit('/').next().unwrap_or(&f));
        for o in ecad_datasheet::ends::orders(&pages) {
            let note = if o.is_sold { "" } else { "not yet sold" };
            println!("  {} {} {} {note}", o.order, o.product, o.code.as_deref().unwrap_or("?"));
        }
    }
}
