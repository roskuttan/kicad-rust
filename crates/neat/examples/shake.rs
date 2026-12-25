//! Drags the parts of finished pages about, tidies them, and compares how hard they are to read:
//! `shake [-o FOLDER] FILE.kicad_sch...`

use ecad_geom::pt;
use ecad_neat::{faults, tidy};
use ecad_schematic::{Design, Nets};
use rayon::prelude::*;

const STEP: i32 = 1_270_000;

fn names(d: &Design) -> Vec<(String, usize)> {
    Nets::new(d).all.into_iter().map(|n| (n.name, n.nodes.len())).collect()
}

fn main() {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let mut folder = None;
    if files.first().is_some_and(|f| f == "-o") {
        folder = files.get(1).cloned();
        files.drain(..2.min(files.len()));
    }
    let lines: Vec<(String, [f64; 3])> = files
        .par_iter()
        .with_max_len(1)
        .filter_map(|f| {
            let mut d = Design::load(f.as_ref()).ok()?;
            let old = names(&d);
            let (page, clean) = (d.sheets[0].page, faults(&d, 0));
            // Always the same shaking, so that results can be compared.
            let mut seed = 0x2545_F491_4F6C_DD1Du64;
            let mut dice = |n: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 20) % n
            };
            let mut shaken = 0;
            for i in d.sheets[0].parts.clone() {
                let by = pt((dice(9) as i32 - 4) * STEP, (dice(9) as i32 - 4) * STEP);
                let node = d.symbol(&d.parts[i]).node;
                let mut trial = d.clone();
                let done = trial.edit(page, "Shake", |e| {
                    e.drag(&[node], by)?;
                    e.tidy()
                });
                if done.is_ok() && names(&trial) == old {
                    d = trial;
                    shaken += 1;
                }
            }
            let messy = faults(&d, 0);
            if let Some(folder) = &folder {
                let _ = std::fs::create_dir_all(folder);
                let name = std::path::Path::new(f).file_stem()?.to_string_lossy().into_owned();
                let _ = std::fs::write(format!("{folder}/{name}.shaken.kicad_sch"), d.pages[page].1.doc.write(Default::default()));
            }
            let start = std::time::Instant::now();
            let done = tidy(&mut d, 0).ok()?;
            let time = start.elapsed().as_secs_f64();
            if let Some(folder) = &folder {
                let name = std::path::Path::new(f).file_stem()?.to_string_lossy().into_owned();
                let _ = std::fs::write(format!("{folder}/{name}.tidied.kicad_sch"), d.pages[page].1.doc.write(Default::default()));
            }
            let s = [clean.score(), messy.score(), done.after.score()];
            let line = format!(
                "{f}: {shaken} shaken, score {:.0} > {:.0} > {:.0}, bends {} > {} > {}, {time:.2} s",
                s[0], s[1], s[2], clean.bends, messy.bends, done.after.bends
            );
            Some((line, s))
        })
        .collect();
    let mut sum = [0.0; 3];
    for (line, s) in lines {
        println!("{line}");
        (0..3).for_each(|k| sum[k] += s[k]);
    }
    println!("all: {:.0} > {:.0} > {:.0}", sum[0], sum[1], sum[2]);
}
