//! What a file of Allegro is made of: `allegro FILE...`, or `allegro FILE nets|layers|kinds`.

use ecad_cadence::allegro::blocks::{Block, Definitions, FilmName, Value};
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
                "regions" => {
                    for (key, b) in f.all() {
                        let Some(on) = b.on().filter(|o| o.class == 0x16) else { continue };
                        let (table, fields) = match b {
                            Block::Area(a) => (a.table, a.fields),
                            Block::Rect(r) => (0, r.fields),
                            _ => (0, 0),
                        };
                        let name = match f.get(table) {
                            Some(Block::Table(t)) => format!("{:x} {:?}", t.kind, f.string(t.name)),
                            other => format!("{other:?}").chars().take(80).collect(),
                        };
                        let all: Vec<String> = f
                            .fields(fields, key)
                            .map(|f| format!("{:x}={:?}", f.code, f.value))
                            .collect();
                        println!("{key:x} on {:x} {name} [{}]", on.sub, all.join(", "));
                    }
                }
                "dimensions" => {
                    let mut members: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
                    for (of, all) in f.groups() {
                        all.into_iter().for_each(|g| members.entry(g).or_default().push(of));
                    }
                    for (key, b) in f.all() {
                        let Block::Table(t) = b else { continue };
                        if t.kind != 0x23 {
                            continue;
                        }
                        print!("{key:x}");
                        for field in f.fields(t.fields, key) {
                            match &field.value {
                                Value::List(all) => {
                                    let all: Vec<i32> = all.iter().map(|v| *v as i32).collect();
                                    print!(" {:x}={all:?}", field.code);
                                }
                                other => print!(" {:x}={other:?}", field.code),
                            }
                        }
                        println!();
                        for m in members.get(&key).into_iter().flatten() {
                            match f.get(*m) {
                                Some(Block::Graphic(g)) => {
                                    print!("  graphic {:x}/{:x}", g.on.class, g.on.sub);
                                    for (_, b) in f.from(g.first, *m) {
                                        match b {
                                            Block::Line(l) => print!(" {:?}-{:?}", l.start, l.end),
                                            Block::Arc(l) => {
                                                print!(" {:?}~{:?}", l.start, l.end);
                                            }
                                            _ => {}
                                        }
                                    }
                                    println!();
                                }
                                Some(Block::Placed(p)) => {
                                    println!("  symbol at {:?} angle {}", p.at, p.angle);
                                    for (k, b) in f.from(p.texts, *m) {
                                        let Block::Text(t) = b else { continue };
                                        let text = match f.get(t.letters) {
                                            Some(b) => format!("{b:?}"),
                                            None => String::new(),
                                        };
                                        println!(
                                            "    text {k:x} {:x}/{:x} {text} at {:?} angle {}",
                                            t.on.class, t.on.sub, t.at, t.angle
                                        );
                                    }
                                    for (k, b) in f.from(p.graphics, *m) {
                                        let Block::Graphic(g) = b else { continue };
                                        print!("    lines {:x}/{:x}", g.on.class, g.on.sub);
                                        for (_, b) in f.from(g.first, k) {
                                            if let Block::Line(l) = b {
                                                print!(" {:?}-{:?}", l.start, l.end);
                                            }
                                        }
                                        println!();
                                    }
                                }
                                Some(b) => println!("  {}", &format!("{b:?}")[..60]),
                                None => {}
                            }
                        }
                    }
                }
                "groups" => {
                    let said = |fields: u32, owner: u32| {
                        let all: Vec<String> = f
                            .fields(fields, owner)
                            .map(|f| format!("{:x}={:?}", f.code, f.value))
                            .collect();
                        all.join(", ")
                    };
                    for (key, b) in f.all() {
                        if let Block::Table(t) = b {
                            println!(
                                "table {key:x} {:x} {:?} [{}]",
                                t.kind,
                                f.string(t.name),
                                said(t.fields, key)
                            );
                        }
                    }
                    for (key, b) in f.all() {
                        if let Block::Member(m) = b {
                            let name = |k: u32| match f.get(k) {
                                Some(Block::Table(t)) => {
                                    format!("table {:x} {:?}", t.kind, f.string(t.name))
                                }
                                Some(Block::Net(n)) => format!("net {:?}", f.string(n.name)),
                                Some(b) => format!("{b:?}").chars().take(30).collect(),
                                None => format!("- {k:x}"),
                            };
                            println!("member {key:x} {} IN {}", name(m.of), name(m.group));
                        }
                    }
                    for (key, b) in f.chain(f.head.nets) {
                        let Block::Net(n) = b else { continue };
                        let mut line =
                            format!("net {:?} [{}]", f.string(n.name), said(n.fields, key));
                        let mut at = n.group;
                        for _ in 0..6 {
                            match f.get(at) {
                                Some(Block::Member(m)) => {
                                    line += &format!(
                                        " < {at:x} of {:x} [{}]",
                                        m.of,
                                        said(m.fields, at)
                                    );
                                    at = m.group;
                                }
                                Some(Block::Table(t)) => {
                                    line += &format!(" << {:x} {:?}", t.kind, f.string(t.name));
                                    break;
                                }
                                Some(b) => {
                                    let b = format!("{b:?}");
                                    line += &format!(" ?? {}", &b[..b.len().min(60)]);
                                    break;
                                }
                                None => break,
                            }
                        }
                        println!("{line}");
                    }
                }
                "rules" => {
                    let name = |key: u32, fields: u32, owner: u32| {
                        let all: Vec<String> = f
                            .fields(fields, owner)
                            .map(|f| format!("{:x}={:?}", f.code, f.value))
                            .collect();
                        format!("{key:x} {:?} [{}]", f.string(key), all.join(", "))
                    };
                    for (key, b) in f.chain(f.head.constraints) {
                        match b {
                            Block::Constraints(c) => {
                                println!("physical {}", name(c.name, c.fields, key));
                                let mut last = None;
                                for (i, l) in c.layers.iter().enumerate() {
                                    if last != Some(l) {
                                        println!("  {i} {l:?}");
                                    }
                                    last = Some(l);
                                }
                                let vias: Vec<&String> =
                                    c.vias.iter().filter(|v| !v.is_empty()).collect();
                                println!("  {vias:?}");
                            }
                            Block::Spacing(c) => {
                                println!(
                                    "{} {}",
                                    if c.same_net { "same" } else { "spacing" },
                                    name(c.name, c.fields, key)
                                );
                                let mut last = None;
                                for (i, l) in c.layers.iter().enumerate() {
                                    if last != Some(l) {
                                        println!("  {i} {l:?}");
                                    }
                                    last = Some(l);
                                }
                            }
                            _ => println!("other"),
                        }
                    }
                }
                "stacks" => {
                    let mut all: BTreeMap<_, (usize, Vec<String>)> = BTreeMap::new();
                    for (_, b) in f.all() {
                        let Block::Stack(s) = b else { continue };
                        let own =
                            s.layers.iter().flat_map(|l| [(100, l[0]), (101, l[1]), (102, l[2])]);
                        let fixed = s.fixed.iter().enumerate().map(|(i, s)| (i, *s));
                        for (slot, shape) in fixed.chain(own) {
                            let e = all.entry((slot, shape.kind)).or_default();
                            e.0 += 1;
                            let text = format!(
                                "{}:{:?}/{}/{:?}/{:x}",
                                f.string(s.name),
                                shape.size,
                                shape.corner,
                                shape.offset,
                                shape.drawing
                            );
                            if e.1.len() < 3 && !e.1.contains(&text) {
                                e.1.push(text);
                            }
                        }
                    }
                    for ((slot, kind), (n, texts)) in all {
                        println!("{slot} {kind:x} {n} {}", texts.join(" "));
                    }
                    for (_, b) in f.all() {
                        let Block::Stack(s) = b else { continue };
                        println!(
                            "stack {} start {} layers {} drill {} slot {:?} offset {:?} plated {} kind {:?} array {:?}",
                            f.string(s.name),
                            s.start,
                            s.layers.len(),
                            s.drill,
                            s.slot,
                            s.offset,
                            s.plated,
                            s.kind,
                            s.array
                        );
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
