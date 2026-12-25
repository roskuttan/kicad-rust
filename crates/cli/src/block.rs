use crate::Outcome;
use crate::around::texts;
use ecad_blocks::ready::{self, Ready, Supply, UsbC};
use ecad_blocks::{Shelf, make, put};
use ecad_schematic::Design;
use std::path::Path;
use std::process::ExitCode;

/// `ecad block SCHEMATIC make NAME PART...`, `again NAME`, `keep NAME [--replace]` or `put NAME`,
/// `ready usb-c [--power-only]`,
/// `ready supply --in LOW[-HIGH] --out VOLTS --current AMPS [--air DEGREES]`, and
/// `ecad block list`. `--try` with `ready` only shows what would be added.
pub fn run(words: &[&str]) -> Outcome {
    let shelf = Shelf::usual().ok_or("there is no folder for blocks: HOME is not set")?;
    let (top, words) = match words {
        ["list"] => {
            for k in shelf.list() {
                println!("{}{}{}", k.name, if k.description.is_empty() { "" } else { ": " }, k.description);
            }
            eprintln!("from {}", shelf.folder().display());
            return Ok(ExitCode::SUCCESS);
        }
        [top, words @ ..] => (*top, words),
        [] => return Err("which schematic?".into()),
    };
    let mut design = Design::load(Path::new(top)).map_err(|e| format!("{top}: {e}"))?;
    let old = texts(&design);
    let block = |design: &Design, name: &str| {
        let own = |s: &ecad_schematic::Sheet| s.parent.is_some() && s.own_name.eq_ignore_ascii_case(name);
        design.sheets.iter().position(own).ok_or(format!("there is no block '{name}'"))
    };
    match *words {
        ["make", name, ref parts @ ..] => {
            let mut sheet = None;
            let mut chosen = Vec::new();
            for reference in parts {
                let mut found = design.parts.iter().filter(|p| p.reference == **reference).peekable();
                let first = found.peek().ok_or(format!("there is no part '{reference}'"))?.sheet;
                if *sheet.get_or_insert(first) != first {
                    return Err(format!("{reference} is on another page than the others").into());
                }
                chosen.extend(found.filter(|p| p.sheet == first).map(|p| design.symbol(p).node));
            }
            let made = make(&mut design, sheet.ok_or("which parts?")?, &chosen, name)?;
            match made.pins.is_empty() {
                true => println!("made {name}, which needs no pins: only supplies go in and out"),
                false => println!("made {name} with the pins {}", made.pins.join(", ")),
            }
            if !made.shared.is_empty() {
                println!("all uses of it share {}", made.shared.join(", "));
            }
        }
        ["again", name] => {
            let sheet = block(&design, name)?;
            let (page, above) = (design.sheets[sheet].page, design.sheets[sheet].parent);
            let new = put(&mut design, above.map_or(0, |a| a.0), page, name, None)?;
            println!("added {}", new.parts.join(", "));
        }
        ["keep", name, ref options @ ..] if options.iter().all(|o| *o == "--replace") => {
            let sheet = block(&design, name)?;
            let kept = shelf.keep(&design, sheet, name, "", !options.is_empty())?;
            println!("kept in {}", kept.file.parent().unwrap_or(&kept.file).display());
        }
        ["put", name] => {
            let kept = shelf.find(name).ok_or(format!("no block '{name}' was kept"))?;
            let new = shelf.put(&mut design, 0, &kept, None)?;
            println!("added {}", new.parts.join(", "));
        }
        ["ready", ref ask @ ..] => {
            let block = ready_block(ask)?;
            println!("{}", block.summary);
            let notes = match ask.contains(&"--try") {
                true => block.notes.clone(),
                false => ready::add(&mut design, 0, &block, None)?.1,
            };
            for n in &notes {
                let part = format!("{} {}", n.reference, n.value);
                println!("  {:<22} {}: {}", part.trim(), n.role, n.why);
            }
            println!("to check:");
            block.check.iter().for_each(|c| println!("  {c}"));
        }
        _ => return Err("make NAME PART..., again NAME, keep NAME or put NAME or ready usb-c|supply?".into()),
    }
    let new = texts(&design);
    for (i, (path, _)) in design.pages.iter().enumerate() {
        if design.is_used(i) && old.get(i) != Some(&new[i]) {
            std::fs::write(path, &new[i])?;
            eprintln!("saved {}", path.display());
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Works out `usb-c [--power-only]` or `supply --in 7-15 --out 3.3 --current 0.5 [--air 50]`.
fn ready_block(ask: &[&str]) -> Result<Ready, String> {
    let usage = "ready usb-c [--power-only], or ready supply --in LOW[-HIGH] --out VOLTS --current AMPS [--air DEGREES]";
    let (kind, options) = ask.split_first().ok_or(usage)?;
    let mut numbers = std::collections::HashMap::new();
    let mut data = true;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        match (*kind, *option) {
            (_, "--try") => {}
            ("usb-c", "--power-only") => data = false,
            ("supply", "--in" | "--out" | "--current" | "--air") => {
                let value = options.next().ok_or(format!("{option} needs a number"))?;
                let number = |s: &str| {
                    let plain = s.trim_end_matches(['V', 'A', 'C']);
                    plain.parse::<f64>().map_err(|_| format!("'{value}' after {option} is not a number"))
                };
                let range = value.split_once('-').filter(|(low, _)| *option == "--in" && !low.is_empty());
                let both = match range {
                    Some((low, high)) => (number(low)?, number(high)?),
                    None => (number(value)?, number(value)?),
                };
                numbers.insert(*option, both);
            }
            _ => return Err(usage.into()),
        }
    }
    let get = |name: &str| numbers.get(name).copied().ok_or(format!("{name} is missing: {usage}"));
    match *kind {
        "usb-c" => Ok(ready::usb_c(UsbC { data })),
        "supply" => ready::supply(Supply {
            input: get("--in")?,
            output: get("--out")?.0,
            current: get("--current")?.0,
            ambient: numbers.get("--air").map_or(50.0, |n| n.0),
        }),
        _ => Err(usage.into()),
    }
}
