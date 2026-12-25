use crate::files;
use ecad_board::{Board, ReadError};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::Instant;

pub fn run(paths: &[&str]) -> crate::Outcome {
    let files = files::collect(paths, &["kicad_pcb"])?;
    if let [file] = files.as_slice() {
        return one(file);
    }
    many(&files)
}

fn one(path: &std::path::Path) -> crate::Outcome {
    let text = std::fs::read_to_string(path)?;
    let start = Instant::now();
    let b = Board::parse(text)?;
    let took = start.elapsed();
    let pads: usize = b.footprints.iter().map(|f| f.pads.len()).sum();
    let copper = b.layers.iter().filter(|l| l.layer.is_copper()).count();
    println!(
        "{} (format {}, read in {took:.1?})",
        path.display(),
        b.version
    );
    println!("  {copper} copper layers, {} nets", b.nets.len() - 1);
    println!("  {} footprints, {pads} pads", b.footprints.len());
    println!(
        "  {} tracks, {} vias, {} zones",
        b.tracks.len(),
        b.vias.len(),
        b.zones.len()
    );
    println!("  {} drawings, {} texts", b.shapes.len(), b.texts.len());
    for (kind, n) in count_others(&b) {
        println!("  not interpreted yet: {n} x {kind}");
    }
    for w in &b.warnings {
        println!("  warning at byte {}: {}", b.doc.offset(w.node), w.message);
    }
    Ok(ExitCode::SUCCESS)
}

fn count_others(b: &Board) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    let inner = b
        .footprints
        .iter()
        .flat_map(|f| f.others.iter().map(|o| format!("footprint/{}", o.0)));
    for k in b.others.iter().map(|o| o.0.clone()).chain(inner) {
        *m.entry(k).or_default() += 1;
    }
    m
}

fn many(files: &[std::path::PathBuf]) -> crate::Outcome {
    let results: Vec<_> = files
        .par_iter()
        .map(|path| {
            let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
            Ok(Board::parse(text).map(|b| {
                let warnings: Vec<_> = b.warnings.iter().map(|w| w.message.clone()).collect();
                (count_others(&b), warnings)
            }))
        })
        .collect::<std::io::Result<Vec<Result<_, ReadError>>>>()?;
    let mut others: BTreeMap<String, usize> = BTreeMap::new();
    let mut warnings: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut read = 0;
    for (i, result) in results.into_iter().enumerate() {
        match result {
            Err(e) => println!("cannot read {}: {e}", files[i].display()),
            Ok((o, w)) => {
                read += 1;
                o.into_iter()
                    .for_each(|(k, n)| *others.entry(k).or_default() += n);
                w.into_iter()
                    .for_each(|m| warnings.entry(m).or_insert((0, i)).0 += 1);
            }
        }
    }
    println!("{read} of {} boards read", files.len());
    for (k, n) in others {
        println!("not interpreted yet: {n} x {k}");
    }
    for (m, (n, first)) in warnings {
        println!("warning, {n} x: {m} (first in {})", files[first].display());
    }
    Ok(ExitCode::SUCCESS)
}
