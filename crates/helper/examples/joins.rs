//! How often whole interfaces are joined as the engineers did it. Takes finished designs, forgets
//! what is connected, and joins every two chips that had at least two signals in common:
//! `joins FILE.kicad_sch...`, with env `EACH` to see every wire that was crossed.

use ecad_helper::join::links;
use ecad_helper::view::View;
use ecad_roles::NetKind;
use ecad_schematic::{Design, Nets};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Wires as drawn by the engineer, wires to other pins of the same two chips, and wires between
/// pins that the engineer used for something else or not at all.
#[derive(Default)]
struct Count {
    links: usize,
    right: usize,
    crossed: usize,
    other: usize,
}

fn main() {
    let mut sum: BTreeMap<&str, Count> = BTreeMap::new();
    for f in std::env::args().skip(1) {
        let Ok(design) = Design::load(Path::new(&f)) else { continue };
        let nets = Nets::new(&design);
        let view = View::of(&design, &nets);
        // For every two chips, the pins of each that are connected.
        let mut pairs: BTreeMap<(usize, usize), BTreeSet<(String, String)>> = BTreeMap::new();
        for (n, net) in nets.all.iter().enumerate() {
            if view.kinds[n] != NetKind::Signal || net.nodes.len() > 12 {
                continue;
            }
            let on: Vec<(usize, &str)> = net
                .nodes
                .iter()
                .filter_map(|q| {
                    let chip = view.chips.iter().find(|c| c.reference == q.reference)?;
                    Some((chip.part, q.pin.as_str()))
                })
                .collect();
            for (a, p) in &on {
                for (b, q) in on.iter().filter(|(b, _)| a < b) {
                    pairs.entry((*a, *b)).or_default().insert(((*p).to_owned(), (*q).to_owned()));
                }
            }
        }
        let mut open = Nets::new(&design);
        open.all.clear();
        for ((a, b), truth) in pairs.iter().filter(|p| p.1.len() >= 2) {
            let mut seen = BTreeSet::new();
            for link in links(&design, &open, *a, *b) {
                if !seen.insert(link.bus) {
                    continue;
                }
                // Only what the engineer joined, too.
                let mut own = Count { links: 1, ..Count::default() };
                let first = &design.parts[*a].reference;
                for w in &link.wires {
                    let (p, q) = if w.from.reference == *first {
                        (&w.from, &w.to)
                    } else {
                        (&w.to, &w.from)
                    };
                    if truth.contains(&(p.number.clone(), q.number.clone())) {
                        own.right += 1;
                    } else if truth.iter().any(|t| t.0 == p.number)
                        && truth.iter().any(|t| t.1 == q.number)
                    {
                        own.crossed += 1;
                        if std::env::var_os("EACH").is_some() {
                            println!(
                                "{f}: {} {}.{} {} -- {}.{} {}",
                                link.name,
                                p.reference,
                                p.number,
                                p.name,
                                q.reference,
                                q.number,
                                q.name
                            );
                        }
                    } else {
                        own.other += 1;
                    }
                }
                if own.right + own.crossed == 0 {
                    continue;
                }
                let s = sum.entry(link.bus.word()).or_default();
                s.links += own.links;
                s.right += own.right;
                s.crossed += own.crossed;
                s.other += own.other;
            }
        }
    }
    println!("{:8}{:>7}{:>7}{:>9}{:>7}", "", "links", "right", "crossed", "other");
    for (bus, c) in sum {
        println!("{bus:8}{:7}{:7}{:9}{:7}", c.links, c.right, c.crossed, c.other);
    }
}
