//! What a file of Allegro is made of: `dump FILE...`, or `dump FILE nets|layers|kinds`.

use ecad_cadence::allegro::blocks::Block;
use ecad_cadence::allegro::file::File;
use std::collections::BTreeMap;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    for name in args.iter().filter(|a| std::path::Path::new(a).exists()) {
        let data = std::fs::read(name).unwrap();
        let start = std::time::Instant::now();
        let Some(f) = File::read(&data) else {
            println!("{name}: cannot be read");
            continue;
        };
        println!(
            "{name}: {:?} {} {:?} {}, {} of {} objects, gaps {:?}, {} nm, {:?}",
            f.head.version,
            f.head.known,
            f.head.role,
            f.head.program,
            f.blocks.len(),
            f.head.objects,
            f.gaps,
            f.head.unit,
            start.elapsed()
        );
        for what in &args[1..] {
            match what.as_str() {
                "nets" => {
                    for (_, b) in f.chain(f.head.nets) {
                        let Block::Net(n) = b else { continue };
                        println!("{}", f.string(n.name));
                    }
                }
                "layers" => {
                    for class in 0..28 {
                        for (i, l) in f.layer_names(class).iter().enumerate() {
                            println!("{class:x} {i:x} {} {:x}", l.name, l.flags);
                        }
                    }
                }
                "on" => {
                    let mut all = BTreeMap::new();
                    for (_, b) in f.all() {
                        if let Some(on) = b.on() {
                            let kind = format!("{b:?}");
                            let kind = kind.split('(').next().unwrap_or("").to_owned();
                            *all.entry((on.class, on.sub, kind)).or_insert(0) += 1;
                        }
                    }
                    for ((class, sub, kind), n) in all {
                        println!("{class:x} {sub:x} {kind} {n}");
                    }
                }
                _ => {}
            }
        }
    }
}
