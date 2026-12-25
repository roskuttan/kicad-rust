//! Lists the records of schematic sheets and symbols.

fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let data = std::fs::read(&path).expect("a file");
    let file = ecad_altium::Compound::read(&data).expect("a compound file");
    for s in file.streams() {
        println!("== {} ({} bytes)", s.path, s.data.len());
        let mut rest = s.data.as_slice();
        let mut number = 0;
        while let Some((head, more)) = rest.split_first_chunk::<4>() {
            let n = u32::from_le_bytes(*head);
            let size = (n & 0x00ff_ffff) as usize;
            let (record, next) = more.split_at(size.min(more.len()));
            let text: String = record
                .iter()
                .take(3000)
                .map(|b| if (0x20..0x7f).contains(b) { *b as char } else { '\u{b7}' })
                .collect();
            println!("{} [{}] {text}", number as i64 - 1, n >> 24);
            number += 1;
            rest = next;
        }
    }
}
