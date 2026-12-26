//! Looks for each figure of `facts.txt` in the text that another program (`pdftotext -layout`) reads
//! from the same page: `facts_again facts.txt SHEETS.tsv FOLDER OUT.txt`. The values of one figure have
//! to stand in one line, in their order, or the lower and the upper limit each beside the usual value.
//! The second file says which text belongs to a name. Only what was found again is written.

use std::collections::HashMap;

fn numbers(line: &str) -> Vec<f64> {
    let line = line.replace(['−', '–', '—'], "-").replace("- ", " ");
    line.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .filter_map(|t| t.trim_end_matches(['.', '-']).parse().ok())
        .collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [facts, sheets, folder, out] = &args[..] else {
        return Err("facts.txt SHEETS.tsv FOLDER OUT.txt".into());
    };
    let mut kept = String::new();
    let sheets = std::fs::read_to_string(sheets)?;
    let of: HashMap<&str, &str> = sheets.lines().filter_map(|l| l.split_once('\t')).collect();
    let (mut good, mut bad) = (0, 0);
    for line in std::fs::read_to_string(facts)?.lines().filter(|l| !l.starts_with('#')) {
        let mut words = line.split(' ');
        let name = words.next().unwrap_or_default().split('|').next().unwrap_or_default();
        let Some(text) =
            of.get(name).and_then(|f| std::fs::read_to_string(format!("{folder}/{f}")).ok())
        else {
            println!("{name}: no text");
            continue;
        };
        let pages: Vec<&str> = text.split('\u{c}').collect();
        let mut again = Vec::new();
        for (key, value) in words.filter_map(|w| w.split_once('=')) {
            if matches!(key, "sheet" | "way") {
                again.push(format!("{key}={value}"));
                continue;
            }
            let mut is_good = true;
            let (values, page) = value.split_once('#').unwrap_or((value, "1"));
            let page: usize = page.parse()?;
            let lines: Vec<Vec<f64>> = pages
                [(page - 1).min(pages.len())..(page + 1).min(pages.len())]
                .iter()
                .flat_map(|p| p.lines())
                .map(numbers)
                .collect();
            for one in values.split(';') {
                let values = one.split('@').next().unwrap_or_default();
                let all: Vec<Option<f64>> = values.split('~').map(|v| v.parse().ok()).collect();
                let find = |want: Vec<f64>| {
                    lines.iter().any(|l| {
                        [1e-12, 1e-9, 1e-6, 1e-3, 1.0, 1e3, 1e6, 1e9, 1e-2].iter().any(|times| {
                            let mut from = 0;
                            want.iter().all(|w| {
                                let is_same =
                                    |v: &f64| (v * times - w).abs() <= 1e-4 * w.abs() + 1e-15;
                                let at = l[from..].iter().position(is_same);
                                at.inspect(|i| from += i + 1).is_some()
                            })
                        })
                    })
                };
                let part = |of: &[Option<f64>]| find(of.iter().flatten().copied().collect());
                // `±5` is written once. The limits over all temperatures have a row of their own.
                let is_both = all[1].is_none() && all[0] == all[2].map(|v| -v);
                let is_there = part(&all)
                    || is_both && part(&all[2..])
                    || all[1].is_some()
                        && all.iter().all(|v| part(&[*v]))
                        && (part(&all[..2]) || part(&all[1..]));
                if is_there {
                    good += 1;
                } else {
                    bad += 1;
                    is_good = false;
                    println!("{name}\t{key}={one}\tpage {page}");
                }
            }
            if is_good {
                again.push(format!("{key}={value}"));
            }
        }
        // The sheet, the kind and at least three figures.
        if again.len() > 4 {
            kept +=
                &format!("{} {}\n", line.split(' ').next().unwrap_or_default(), again.join(" "));
        }
    }
    std::fs::write(out, kept)?;
    println!("{good} found again, {bad} not");
    Ok(())
}
