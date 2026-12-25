//! Writes one stream of an Altium file as text.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = std::fs::read(&args[0]).expect("a file");
    let file = ecad_altium::Compound::read(&data).expect("a compound file");
    let s = file.stream(&args[1]).expect("a stream");
    let text: String =
        s.iter().map(|b| if (0x20..0x7f).contains(b) { *b as char } else { '\u{b7}' }).collect();
    println!("{text}");
}
