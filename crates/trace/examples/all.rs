//! Draws every signal of schematics on a page of its own, and checks that each page tells the
//! truth: `all FILE.kicad_sch...`

use ecad_neat::{FaultKind, faults};
use ecad_schematic::{Design, Net, Nets};
use rayon::prelude::*;
use std::collections::{BTreeSet, HashSet};

fn pins(n: &Net) -> BTreeSet<(String, String)> {
    n.nodes.iter().map(|n| (n.reference.clone(), n.pin.clone())).collect()
}

fn main() {
    let mut sums = ([0usize; 8], 0, 0);
    for f in std::env::args().skip(1) {
        let Ok(d) = Design::load(f.as_ref()) else { continue };
        let nets = Nets::new(&d);
        let start = std::time::Instant::now();
        let all: Vec<_> = (0..nets.all.len())
            .into_par_iter()
            .filter_map(|n| {
                let t = ecad_trace::trace(&d, &nets, n)?;
                let mut wrong = Vec::new();
                let drawn: HashSet<BTreeSet<(String, String)>> =
                    Nets::new(&t.design).all.iter().map(pins).collect();
                for net in t.signals.iter().flat_map(|s| &s.nets) {
                    let real = &nets.all[net.net];
                    if !drawn.contains(&pins(real)) {
                        wrong.push(real.name.clone());
                    }
                }
                let faults = faults(&t.design, 0);
                Some((nets.all[n].name.clone(), wrong, FaultKind::ALL.map(|k| faults.count(k))))
            })
            .collect();
        let time = start.elapsed().as_secs_f64();
        let bad = all.iter().filter(|a| !a.1.is_empty()).count();
        println!(
            "{f}: {} signals, {bad} wrong, {:.1} ms each",
            all.len(),
            time * 1e3 / all.len().max(1) as f64
        );
        for (name, wrong, _) in all.iter().filter(|a| !a.1.is_empty()).take(5) {
            println!("  {name}: {wrong:?}");
        }
        for (name, _, faults) in all.iter().filter(|a| a.2.iter().sum::<usize>() > 0).take(3) {
            println!("  {name}: faults {faults:?}");
        }
        sums.1 += all.len();
        sums.2 += bad;
        all.iter().for_each(|a| (0..8).for_each(|k| sums.0[k] += a.2[k]));
    }
    println!("{} signals, {} wrong", sums.1, sums.2);
    for (k, kind) in FaultKind::ALL.iter().enumerate() {
        println!("{:>6} {}", sums.0[k], kind.words());
    }
}
