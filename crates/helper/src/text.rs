//! The table as a text file, so that a change to it can be read.
//!
//! One line for each pin or supply, with tabs between its parts:
//!
//! ```text
//! projects 120
//! weights 0.1 0.2 ...
//! pin   =CHIP PIN  open used projects  [KIND FAR open used projects VALUE*COUNT...]...
//! feed  =CHIP PIN  designs pins projects  [count some projects VALUE*COUNT...] twice
//! ```

use crate::around::Far;
use crate::suggest::{FACTS, Weights};
use crate::table::{About, Fed, Seen, Table, Values, With};
use crate::view::Kind;
use std::fmt::Write;

fn number(n: f64) -> String {
    let t = format!("{n:.2}");
    t.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn about(a: &About) -> String {
    match a {
        About::Chip(chip, pin) => format!("={chip} {pin}"),
        About::Name(pin) => format!("n{pin}"),
        About::Alike(pin) => format!("a{pin}"),
        About::Any => "*".to_owned(),
    }
}

fn read_about(t: &str) -> Option<About> {
    let rest = t.get(1..)?;
    Some(match t.as_bytes()[0] {
        b'=' => {
            let (chip, pin) = rest.rsplit_once(' ')?;
            About::Chip(chip.to_owned(), pin.to_owned())
        }
        b'n' => About::Name(rest.to_owned()),
        b'a' => About::Alike(rest.to_owned()),
        _ => About::Any,
    })
}

fn far(f: &Far) -> String {
    match f {
        Far::Ground => "g".to_owned(),
        Far::Supply => "s".to_owned(),
        Far::Signal => "x".to_owned(),
        Far::Pin(p) => format!("p{p}"),
    }
}

fn read_far(t: &str) -> Far {
    match t {
        "g" => Far::Ground,
        "s" => Far::Supply,
        "x" => Far::Signal,
        _ => Far::Pin(t[1..].to_owned()),
    }
}

const KINDS: [&str; 7] = ["R", "C", "L", "FB", "D", "LED", "Y"];

fn values(v: &Values) -> String {
    let mut all: Vec<(i16, String)> = v.iter().map(|(n, k)| (*n, number(*k))).collect();
    // As they are written, so that writing again gives the same.
    let size = |k: &String| k.parse::<f64>().unwrap_or(0.0);
    all.sort_by(|a, b| size(&b.1).total_cmp(&size(&a.1)).then(a.0.cmp(&b.0)));
    // Rare values never win.
    all.iter().take(6).map(|(n, k)| format!(" {n}*{k}")).collect()
}

fn read_values<'a>(words: impl Iterator<Item = &'a str>) -> Values {
    words
        .filter_map(|w| w.split_once('*'))
        .filter_map(|(n, k)| Some((n.parse().ok()?, k.parse().ok()?)))
        .collect()
}

/// The numbers at the start of a field.
fn numbers<const N: usize>(words: &mut std::str::SplitWhitespace) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    for o in &mut out {
        *o = words.next()?.parse().ok()?;
    }
    Some(out)
}

pub fn write(table: &Table, weights: &Weights) -> String {
    let mut out = format!("projects {}\n", table.projects);
    for w in weights {
        let all: String = w.iter().map(|w| format!(" {w:.3}")).collect();
        let _ = writeln!(out, "weights{all}");
    }
    for (a, s) in &table.pins {
        // Seen once with nothing on it: says next to nothing.
        if s.with.is_empty() && s.projects < 2 {
            continue;
        }
        let [open, used] = s.designs.map(number);
        let _ = write!(out, "pin\t{}\t{open} {used} {}", about(a), s.projects);
        for ((kind, f), w) in &s.with {
            // For pins of any name, a part that was seen once is noise.
            if *a == About::Any && w.projects < 3 {
                continue;
            }
            let [open, used] = w.designs.map(number);
            let kind = KINDS[*kind as usize];
            let _ = write!(
                out,
                "\t{kind} {} {open} {used} {}{}",
                far(f),
                w.projects,
                values(&w.values)
            );
        }
        out.push('\n');
    }
    for (a, f) in &table.fed {
        let _ = write!(
            out,
            "feed\t{}\t{} {} {}",
            about(a),
            number(f.designs),
            number(f.pins),
            f.projects
        );
        for i in 0..2 {
            let (count, some) = (number(f.count[i]), number(f.some[i]));
            let _ = write!(out, "\t{count} {some} {}{}", f.with[i], values(&f.values[i]));
        }
        out.push('\n');
    }
    out
}

fn pin(fields: &mut std::str::Split<char>) -> Option<(About, Seen)> {
    let a = read_about(fields.next()?)?;
    let [open, used, projects] = numbers(&mut fields.next()?.split_whitespace())?;
    let mut seen = Seen { designs: [open, used], projects: projects as u32, ..Seen::default() };
    for f in fields {
        let mut words = f.split_whitespace();
        let kind = words.next()?;
        let kind = Kind::ALL[KINDS.iter().position(|k| *k == kind)?];
        let far = read_far(words.next()?);
        let [open, used, projects] = numbers(&mut words)?;
        let with =
            With { designs: [open, used], projects: projects as u32, values: read_values(words) };
        seen.with.insert((kind, far), with);
    }
    Some((a, seen))
}

fn feed(fields: &mut std::str::Split<char>) -> Option<(About, Fed)> {
    let a = read_about(fields.next()?)?;
    let [designs, pins, projects] = numbers(&mut fields.next()?.split_whitespace())?;
    let mut fed = Fed { designs, pins, projects: projects as u32, ..Fed::default() };
    for i in 0..2 {
        let mut words = fields.next()?.split_whitespace();
        let [count, some, projects] = numbers(&mut words)?;
        (fed.count[i], fed.some[i], fed.with[i]) = (count, some, projects as u32);
        fed.values[i] = read_values(words);
    }
    Some((a, fed))
}

/// Nothing if the text is not a table.
pub fn read(text: &str) -> Option<(Table, Weights)> {
    let mut table = Table::default();
    let mut weights = Weights::default();
    let mut next = 0;
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("projects ") {
            table.projects = n.parse().ok()?;
        } else if let Some(w) = line.strip_prefix("weights ") {
            *weights.get_mut(next)? = numbers::<FACTS>(&mut w.split_whitespace())?;
            next += 1;
        } else if let Some(rest) = line.strip_prefix("pin\t") {
            let (a, seen) = pin(&mut rest.split('\t'))?;
            table.pins.insert(a, seen);
        } else if let Some(rest) = line.strip_prefix("feed\t") {
            let (a, fed) = feed(&mut rest.split('\t'))?;
            table.fed.insert(a, fed);
        }
    }
    Some((table, weights))
}
