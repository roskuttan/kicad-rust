//! What a file of Allegro is made of: `allegro FILE...`, or `allegro FILE nets|layers|kinds`.

use ecad_cadence::allegro::blocks::{Block, Definitions, FilmName};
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
                "fields" => {
                    let mut all: BTreeMap<_, (usize, Vec<String>)> = BTreeMap::new();
                    for (owner, b) in f.all() {
                        let (first, kind) = match b {
                            Block::Component(c) => (c.fields, "component"),
                            Block::Instance(c) => (c.fields, "instance"),
                            Block::Function(c) => (c.fields, "function"),
                            Block::Net(c) => (c.fields, "net"),
                            Block::Track(c) => (c.fields, "track"),
                            Block::Via(c) => (c.fields, "via"),
                            Block::Rect(c) => (c.fields, "rect"),
                            Block::Area(c) => (c.fields, "area"),
                            Block::Graphic(c) => (c.fields, "graphic"),
                            Block::Footprint(c) => (c.fields, "footprint"),
                            Block::Table(c) => (c.fields, "table"),
                            Block::Member(c) => (c.fields, "member"),
                            Block::Constraints(c) => (c.fields, "constraints"),
                            Block::Placed(c) => (c.areas, "placed"),
                            _ => continue,
                        };
                        for field in f.fields(first, owner) {
                            let own = all.entry((kind, field.code, field.kind)).or_default();
                            own.0 += 1;
                            let mut value = format!("{:?}", field.value);
                            value.truncate(90);
                            if own.1.len() < 4 && !own.1.contains(&value) {
                                own.1.push(value);
                            }
                        }
                    }
                    for ((owner, code, kind), (n, values)) in all {
                        println!("{owner} {code:#x} {kind:x} {n} {}", values.join(" "));
                    }
                }
                "blocks" => f.all().for_each(|(k, b)| println!("{k:x} {b:?}")),
                "stack" => {
                    for (k, b) in f.all() {
                        let Block::Raw(_, n, data) = b else { continue };
                        let texts: Vec<_> = data
                            .chunks_exact(4)
                            .enumerate()
                            .filter_map(|(i, c)| {
                                let key = u32::from_le_bytes(c.try_into().unwrap());
                                let text = f.string(key);
                                (key > 1000 && !text.is_empty()).then(|| format!("{i}={text}"))
                            })
                            .collect();
                        if !texts.is_empty() {
                            println!("{k:x} {n:x} {} {}", data.len(), texts.join(" "));
                            for (i, c) in data.chunks_exact(4).enumerate() {
                                let v = i32::from_le_bytes(c.try_into().unwrap());
                                if v != 0 {
                                    print!(" {i}:{v}/{:e}", f32::from_bits(v as u32));
                                }
                            }
                            println!();
                        }
                    }
                }
                "definitions" => {
                    for (k, b) in f.all() {
                        let Block::Definitions(_, all) = b else { continue };
                        let Definitions::Raw(n, all) = all else {
                            println!("{k:x} {all:?}");
                            continue;
                        };
                        println!("{k:x} {n:x}, {}", all.len());
                        for item in all {
                            for (i, c) in item.chunks_exact(4).enumerate() {
                                let v = u32::from_le_bytes(c.try_into().unwrap());
                                match f.string(v) {
                                    _ if v == 0 => {}
                                    "" => print!(" {i}:{v:x}"),
                                    text => print!(" {i}={text}"),
                                }
                            }
                            println!(" {}", item.escape_ascii().to_string().replace("\\x00", "."));
                        }
                    }
                }
                "raw" => {
                    for (k, b) in f.all() {
                        let (name, data) = match b {
                            Block::Raw(_, n, data) => (format!("{n:x}"), data),
                            Block::Property(name, data) => (name.clone(), data),
                            _ => continue,
                        };
                        let head: String =
                            data.iter().take(400).map(|b| b.escape_ascii().to_string()).collect();
                        println!("{k:x} {name} {} {head}", data.len());
                    }
                }
                "films" => {
                    for (_, b) in f.chain(f.head.films) {
                        let Block::Film(film) = b else { continue };
                        let name = match &film.name {
                            FilmName::Text(t) => t,
                            FilmName::Key(k) => f.string(*k),
                        };
                        let mut all = Vec::new();
                        if let Some(Block::FilmLayers(first)) = f.get(film.layers) {
                            for (_, l) in f.from(*first, film.layers) {
                                let Block::FilmLayer(on, _) = l else { continue };
                                all.push(format!("{:x}/{:x}", on.class, on.sub));
                            }
                        }
                        println!("film {name}: {}", all.join(" "));
                    }
                }
                _ => {}
            }
        }
    }
}
