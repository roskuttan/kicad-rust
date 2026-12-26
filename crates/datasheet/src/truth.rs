//! Tables that say what a logic part does. Their headings name its pins once more, and say which
//! are inputs and which are outputs.

use crate::page::{Page, Word};
use crate::pinout::phrases;
use crate::pins::Told;

/// `H`, `L`, `X`, `Q0` or an arrow: what a pin does, not its name.
fn is_level(text: &str) -> bool {
    let t = text.trim_matches(|c| "*() ".contains(c));
    matches!(
        t,
        "" | "H" | "L" | "X" | "Z" | "HZ" | "Hi-Z" | "High-Z" | "0" | "1" | "NC" | "h" | "l"
    ) || !t.chars().any(char::is_alphanumeric)
        || t.contains("hange")
        || t.contains("oggle")
        || t.contains("mpedance")
}

/// Names of one line that count on: `A, B to D` or `D0 to D7`.
fn names(text: &str) -> Vec<String> {
    let mut all = crate::pins::all_names(text);
    all.retain(|n| !n.is_empty() && n.len() < 14);
    all
}

/// All pins that stand over a table of functions.
pub fn read(pages: &[Page]) -> Vec<Told> {
    let mut out = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        let all = phrases(page, &[]);
        let is_title = |p: &&Word| {
            let t = p.text.to_lowercase();
            p.turns == 0
                && t.len() < 40
                && ["function table", "truth table"].iter().any(|n| t.contains(n))
                && !t.starts_with("see")
        };
        for title in all.iter().filter(is_title) {
            table(&all, title, i + 1, &mut out);
        }
    }
    out.extend(listed(pages));
    out
}

fn table(all: &[Word], title: &Word, page: usize, out: &mut Vec<Told>) {
    let mut below: Vec<&Word> = all
        .iter()
        .filter(|p| p.turns == 0 && (title.base + 3.0..title.base + 130.0).contains(&p.base))
        .collect();
    below.sort_by(|a, b| a.base.total_cmp(&b.base));
    // Outputs that can be switched off.
    let is_off = |p: &&Word| matches!(p.text.as_str(), "Z" | "HZ" | "Hi-Z" | "High-Z");
    // The lines of the heading end where the first line has only levels.
    let mut head: Vec<&Word> = Vec::new();
    let (mut ends, mut has_off) = (false, false);
    for line in below.chunk_by(|a, b| b.base - a.base < 2.5) {
        let levels = line.iter().filter(|p| is_level(&p.text)).count();
        let is_short = line.len() < 4 && line.iter().any(|p| ["H", "L"].contains(&p.text.as_str()));
        if levels > 1 && levels * 3 >= line.len() * 2 || is_short {
            ends = true;
            has_off = below.iter().any(is_off);
            break;
        }
        head.extend(line);
    }
    if !ends || head.len() > 60 {
        return;
    }
    // `A data to B bus`
    let is_bus = |p: &&&Word| {
        let t = p.text.to_lowercase();
        ["bus", "port", "data"].iter().any(|w| t.contains(w))
    };
    let mut buses: Vec<String> = Vec::new();
    for p in below.iter().filter(is_bus) {
        let one = p.text.split(|c: char| !c.is_alphanumeric()).filter(|w| ["A", "B"].contains(w));
        buses.extend(one.map(String::from));
    }
    buses.sort();
    buses.dedup();
    if buses.len() == 2 {
        out.push(Told { names: buses, kind: "I/O".to_owned(), about: String::new(), page });
    }
    let side = |p: &Word| {
        let t = p.text.to_lowercase();
        if t.contains("input") {
            Some("Input")
        } else if t.contains("output") {
            Some("Output")
        } else {
            None
        }
    };
    // `Inputs`, or a remark, but not `Input A`.
    let is_over = |p: &&Word| {
        let last = p.text.trim().rsplit(' ').next().unwrap_or_default().to_lowercase();
        last.starts_with("input")
            || last.starts_with("output")
            || side(p).is_some() && last.len() > 3
            || p.text.len() > 24
    };
    let (over, mut pins): (Vec<&Word>, Vec<&Word>) =
        head.into_iter().filter(|p| p.text.chars().any(char::is_alphanumeric)).partition(is_over);
    pins.sort_by(|a, b| a.from.total_cmp(&b.from));
    // The outputs stand at the right, below the middle of their heading.
    let middle = |p: &Word| 0.5 * (p.from + p.to);
    let center = |all: &mut dyn Iterator<Item = f64>| {
        let (a, b) = all.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
        (a <= b).then_some(0.5 * (a + b))
    };
    let title = |of: &str| -> Vec<f64> {
        over.iter().filter(|p| side(p) == Some(of)).map(|p| middle(p)).collect()
    };
    let (inputs, outputs) = (title("Input"), title("Output"));
    let off = |all: &[&Word]| {
        let at = center(&mut all.iter().map(|p| middle(p)));
        let of = center(&mut outputs.iter().copied());
        at.zip(of).map_or(f64::INFINITY, |(a, b)| (a - b).abs())
    };
    // Where it isn't clear which are the outputs, nothing is said.
    let first = (1..pins.len()).min_by(|a, b| off(&pins[*a..]).total_cmp(&off(&pins[*b..])));
    let first = first.filter(|&k| {
        let left = center(&mut pins[..k].iter().map(|p| middle(p)));
        off(&pins[k..]) < 6.0
            && inputs.len() == 1
            && left.is_some_and(|l| (l - inputs[0]).abs() < 12.0)
    });
    // Headings can stand too far at the left. Then an enable is among the outputs.
    let has = |from: usize, all: &[&str]| {
        pins[from..].iter().any(|p| all.contains(&core(&p.text).as_str()))
    };
    let first = first.filter(|&f| !(has(f, &OUTPUTS) && has(f, &INPUTS)));
    let is_port = over.iter().chain(&pins).any(|p| {
        let t = p.text.to_lowercase();
        t.contains("port") || t.contains("bus")
    });
    // Without good headings, the usual names tell. Comparators have inputs P and Q.
    let usual = |p: &Word| {
        let name = core(&p.text);
        match () {
            () if first.is_some() || is_port || has(0, &["P"]) || !has(0, &OUTPUTS) => None,
            () if OUTPUTS.contains(&name.as_str()) => Some("Output"),
            () if INPUTS.contains(&name.as_str()) => Some("Input"),
            () => None,
        }
    };
    for (k, p) in pins.iter().enumerate() {
        // `Input A`
        let kind =
            side(p).or(first.map(|f| if k < f { "Input" } else { "Output" })).or_else(|| usual(p));
        let kind = match kind {
            Some("Output") if has_off => "3-state output",
            k => k.unwrap_or_default(),
        };
        let text = p.text.rsplit(' ').next().filter(|_| side(p).is_some()).unwrap_or(&p.text);
        out.push(Told { names: names(text), kind: kind.to_owned(), about: String::new(), page });
    }
}

/// The name without the number of the unit: `1~{Q}`, `~{Q}2`, `~{OE1}` and `2Y4`. Tables write `Dn`
/// and `nD` for all of them, and drawings `~{E}a` and `~{E}b`.
fn core(name: &str) -> String {
    let is_unit = |c: char| c.is_ascii_digit() || "nabcdx".contains(c);
    let strip = |t: &str| {
        let core = t.trim_start_matches(is_unit).trim_end_matches(is_unit);
        if core.is_empty() { t.to_owned() } else { core.to_owned() }
    };
    let core = strip(name);
    let inside = core.strip_prefix("~{").and_then(|t| t.strip_suffix('}')).map(strip);
    inside.map_or_else(|| core.to_uppercase(), |t| format!("~{{{}}}", t.to_uppercase()))
}

/// The number at the end of a name, such as the 3 of `1C3` and of `A3a`.
fn index(name: &str) -> Option<u32> {
    let t = name.trim_end_matches('}').trim_end_matches(|c: char| "nabcdx".contains(c));
    let t = t.trim_end_matches('}');
    t[t.trim_end_matches(|c: char| c.is_ascii_digit()).len()..].parse().ok()
}

const OUTPUTS: [&str; 6] = ["Y", "Q", "O", "~{Y}", "~{Q}", "~{O}"];
const INPUTS: [&str; 24] = [
    "A", "B", "C", "D", "J", "K", "S", "G", "~{G}", "E", "~{E}", "OE", "~{OE}", "CK", "~{CK}",
    "CP", "CLK", "~{CLK}", "LE", "~{LE}", "CLR", "~{CLR}", "PR", "~{PR}",
];

/// Short names, and the words that tables write for them.
const WORDS: [(&[&str], &str); 7] = [
    (&["PR", "PRE", "SD", "S"], "preset"),
    (&["CLR", "CL", "CD", "R", "MR"], "clear"),
    (&["CK", "CP", "CLK", "C"], "clock"),
    (&["G", "OE", "E", "EN"], "enable"),
    (&["G", "S", "ST"], "strobe"),
    (&["LD", "PE", "PL", "L"], "load"),
    (&["SER", "SI", "DS"], "serial"),
];

/// What a table of functions says about a pin with this name in the drawing.
pub fn find<'a>(told: &'a [Told], drawn: &str) -> Option<&'a Told> {
    let last = drawn.rsplit(' ').next().unwrap_or(drawn);
    let all = || told.iter().flat_map(|t| t.names.iter().map(move |n| (t, n.as_str())));
    let same = |f: &dyn Fn(&str) -> bool| all().find(|(_, n)| f(n)).map(|(t, _)| t);
    let word = crate::pinout::plain(&core(last));
    same(&|n| n == drawn || n == last)
        .or_else(|| {
            // `C2` and `C4` say nothing about `C0`.
            let alike = || all().filter(|(_, n)| core(n) == core(last));
            let has_index = alike().any(|(_, n)| index(n).is_some());
            let same = |n: &str| index(n).is_none() || index(n) == index(last);
            alike().find(|(_, n)| !has_index || same(n)).map(|(t, _)| t)
        })
        // Tables often leave out the line above a name. A line that is there was drawn.
        .or_else(|| {
            let bare = core(last).strip_prefix("~{")?.strip_suffix('}')?.to_owned();
            same(&|n| core(n) == bare)
        })
        .or_else(|| {
            let long = WORDS.iter().filter(|w| w.0.contains(&word.as_str())).map(|w| w.1);
            let long: Vec<&str> = long.collect();
            same(&|n| long.contains(&n.to_lowercase().as_str()))
        })
}

/// `3-State Output Enable Inputs` are inputs, `Side A Inputs or 3-State Outputs` go both ways.
fn kind_of(about: &str) -> &'static str {
    let t = about.to_lowercase();
    let has = |all: &[&str]| all.iter().any(|w| t.contains(w));
    match () {
        () if has(&["enable", "select", "clock", "reset", "clear"]) => "Input",
        () if has(&["input"]) && has(&["output"]) => "I/O",
        () => "",
    }
}

/// Lists below `Pin Names`, without lines around them: `D0 - D7   Data Inputs`.
fn listed(pages: &[Page]) -> Vec<Told> {
    let mut out = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        let all = phrases(page, &[]);
        let is_title = |p: &&Word| {
            let t = p.text.trim_end_matches(':').to_lowercase();
            p.turns == 0 && ["pin names", "pin name", "pin description"].contains(&t.as_str())
        };
        for title in all.iter().filter(is_title) {
            let mut below: Vec<&Word> = all
                .iter()
                .filter(|p| p.turns == 0 && p.base > title.base + 3.0 && p.from > title.from - 5.0)
                .collect();
            below.sort_by(|a, b| a.base.total_cmp(&b.base));
            let mut last = title.base + 10.0;
            let mut found = Vec::new();
            for line in below.chunk_by(|a, b| b.base - a.base < 2.0) {
                let mut line = line.to_vec();
                line.sort_by(|a, b| a.from.total_cmp(&b.from));
                let is_near = line[0].base - last < 2.2 * line[0].size;
                let [name, first, ..] = line[..] else { break };
                let about: Vec<&str> = line[1..].iter().map(|w| w.text.as_str()).collect();
                let about = about.join(" ");
                let is_name = name.text.starts_with(|c: char| c.is_ascii_uppercase() || c == '~');
                if !is_near || !is_name || name.text.len() > 24 || first.from - name.to < 5.0 {
                    break;
                }
                last = line[0].base;
                found.push(Told {
                    names: names(&name.text),
                    kind: kind_of(&about).to_owned(),
                    about,
                    page: i + 1,
                });
            }
            if found.len() > 1 {
                out.extend(found);
            }
        }
    }
    out
}
