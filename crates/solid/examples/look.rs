//! Reads models and says what is in them: `look FILE...`. With `-q` only those with problems.

use rayon::prelude::*;
use std::time::Instant;

fn main() {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let quiet = files.first().is_some_and(|f| f == "-q");
    if quiet {
        files.remove(0);
    }
    std::panic::set_hook(Box::new(|_| {}));
    let start = Instant::now();
    let results: Vec<(f64, bool, String)> = files
        .par_iter()
        .with_max_len(1)
        .map(|name| {
            let start = Instant::now();
            let result = std::fs::read(name).map_err(|e| e.to_string());
            let result = result.and_then(|b| {
                ecad_solid::read(name, &b, Default::default()).map_err(|e| e.to_string())
            });
            let time = start.elapsed().as_secs_f64();
            let short = name.rsplit('/').next().unwrap_or(name);
            match result {
                Err(e) => (time, false, format!("{short}: {e}")),
                Ok(s) => {
                    let size =
                        s.bounds().map_or([0.0; 3], |[a, b]| std::array::from_fn(|i| b[i] - a[i]));
                    let [x, y, z] = size;
                    let text = format!(
                        "{short}: {} triangles, {} materials, {x:.2} x {y:.2} x {z:.2} mm {}",
                        s.triangle_count(),
                        s.pieces.len(),
                        s.warnings.join(", ")
                    );
                    (time, s.warnings.is_empty(), text)
                }
            }
        })
        .collect();
    let good = results.iter().filter(|r| r.1).count();
    for (time, _, text) in results.iter().filter(|r| !quiet || !r.1) {
        println!("{time:6.3} s  {text}");
    }
    let slowest = results.iter().max_by(|a, b| a.0.total_cmp(&b.0));
    println!(
        "{good} of {} without problems in {:.1} s",
        results.len(),
        start.elapsed().as_secs_f64()
    );
    if let Some((time, _, text)) = slowest {
        println!("slowest: {time:.2} s {text}");
    }
}
