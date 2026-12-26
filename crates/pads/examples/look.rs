//! Says what is in board files of PADS: `look FILE…`, with `-l` also layers, films and rules, and with
//! `-p` what lies on which layer.

use ecad_pads::design::*;
use std::collections::{BTreeMap, BTreeSet};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let layers = args.iter().any(|a| a == "-p");
    let long = args.iter().any(|a| a == "-l");
    for path in args.iter().filter(|a| !a.starts_with('-')) {
        let data = std::fs::read(path).expect("the file can be read");
        let Some(d) = ecad_pads::text::read(&data) else {
            println!("{path}: not a board");
            continue;
        };
        let name = path.rsplit('/').next().unwrap_or(path);
        println!(
            "{name}: {} {:?} layers {} texts {} items {} vias {} decals {} types {} parts {} nets {} pins {} routes {} points {} pours {} tests {} rules {} pairs {} values {} films {} jumpers {} skipped {:?}",
            d.version,
            d.unit,
            d.copper,
            d.texts.len(),
            d.items.len(),
            d.vias.len(),
            d.decals.len(),
            d.types.len(),
            d.parts.len(),
            d.nets.len(),
            d.nets.iter().map(|n| n.pins.len()).sum::<usize>(),
            d.nets.iter().map(|n| n.routes.len()).sum::<usize>(),
            d.nets.iter().flat_map(|n| &n.routes).map(Vec::len).sum::<usize>(),
            d.pours.len(),
            d.tests.len(),
            d.rules.len(),
            d.twins.len(),
            d.values.len(),
            d.films.len(),
            d.jumpers.len(),
            d.skipped,
        );
        doubts(&d);
        if layers {
            places(&d);
        }
        if long {
            details(&d);
        }
    }
}

fn doubts(d: &Design) {
    let decals: BTreeSet<&str> = d.decals.iter().map(|d| d.name.as_str()).collect();
    let vias: BTreeSet<&str> = d.vias.iter().map(|d| d.name.as_str()).collect();
    let mut odd: BTreeMap<String, usize> = BTreeMap::new();
    let mut say = |text: String| *odd.entry(text).or_default() += 1;
    for p in &d.parts {
        match d.types.get(&p.kind) {
            None => say(format!("part {} has no type {}", p.name, p.kind)),
            Some(t) => {
                let decal = p.decal.as_ref().or(t.decals.get(p.alternate));
                match decal {
                    None => say(format!("part {} has no decal {}", p.name, p.alternate)),
                    Some(n) if !decals.contains(n.as_str()) => say(format!("no decal {n}")),
                    _ => {}
                }
            }
        }
    }
    for n in &d.nets {
        for p in n.routes.iter().flatten() {
            if let Some(v) = &p.via
                && !vias.contains(v.as_str())
            {
                say(format!("no via {v}"));
            }
            if p.jumper.is_some() {
                say("jumpers".to_owned());
            }
        }
    }
    for i in &d.items {
        if let Some(n) = &i.net
            && !d.nets.iter().any(|m| m.name == *n)
        {
            say(format!("item {} has an unknown net {n}", i.name));
        }
        if i.pieces.is_empty() {
            say(format!("item {} is empty", i.name));
        }
    }
    for p in &d.pours {
        if p.pieces.is_empty() {
            say(format!("pour {:?} is empty", p.kind));
        }
    }
    for (text, n) in odd.iter().take(12) {
        println!("   {n} x {text}");
    }
}

fn details(d: &Design) {
    for (i, l) in &d.layers {
        println!("  layer {i} {l:?}");
    }
    for f in &d.films {
        println!("  film {f:?}");
    }
    for r in &d.rules {
        println!(
            "  rule {:?} against {:?} on {} {:?} {}",
            r.of,
            r.against,
            r.layer,
            r.kind,
            r.values.len()
        );
    }
}
fn places(d: &Design) {
    let mut all: BTreeMap<(i32, String), usize> = BTreeMap::new();
    let mut add = |layer: i32, what: String| *all.entry((layer, what)).or_default() += 1;
    for i in &d.items {
        i.pieces.iter().for_each(|p| add(p.layer, format!("{:?}/{:?}", i.kind, p.kind)));
        i.texts.iter().for_each(|t| add(t.layer, "item text".to_owned()));
    }
    d.texts.iter().for_each(|t| add(t.layer, "text".to_owned()));
    for c in &d.decals {
        c.pieces.iter().for_each(|p| {
            add(p.layer, format!("decal {:?}{}", p.kind, if p.pin.is_some() { " pin" } else { "" }))
        });
        c.texts.iter().for_each(|t| add(t.layer, "decal text".to_owned()));
        c.labels
            .iter()
            .for_each(|t| add(t.look.layer, format!("decal label {} {:?}", t.look.text, t.show)));
        c.stacks.values().flat_map(|s| &s.rows).for_each(|r| add(r.layer, "pad".to_owned()));
    }
    for p in &d.parts {
        p.labels
            .iter()
            .for_each(|t| add(t.look.layer, format!("part label {} {:?}", t.look.text, t.show)));
    }
    d.vias.iter().flat_map(|v| &v.stack.rows).for_each(|r| add(r.layer, "via".to_owned()));
    for ((layer, what), n) in all {
        let info = d.layers.get(&layer).map(|l| format!("{:?} {}", l.kind, l.name));
        println!("   {layer} {} | {what} x{n}", info.unwrap_or_default());
    }
}
