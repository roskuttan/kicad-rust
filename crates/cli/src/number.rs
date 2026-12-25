use ecad_schematic::{NumberOrder, NumberRange, Renumber};
use std::process::ExitCode;

pub fn run(schematic: &str, options: &[&str]) -> crate::Outcome {
    let mut design = crate::convert::load_to_change(schematic.as_ref())?;
    let mut rules = design.project.numbers.clone();
    let (mut which, mut write) = (Renumber::New, true);
    let mut words = options.iter();
    while let Some(&word) = words.next() {
        match word {
            "--all" => which = Renumber::All,
            "--regroup" => which = Renumber::AllAndRegroup,
            "--by-rows" => rules.order = NumberOrder::TopToBottom,
            "--by-columns" => rules.order = NumberOrder::LeftToRight,
            "--hundreds" => rules.range = NumberRange::Hundreds,
            "--thousands" => rules.range = NumberRange::Thousands,
            "--after" => {
                let number = words.next().and_then(|n| n.parse().ok()).filter(|&n: &i32| n >= 0);
                rules.after = number.ok_or("--after needs a number")?;
            }
            "--try" => write = false,
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    design.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    let parts = design.real_parts();
    let renamed = design.edit_all("Number parts", |all| all.number(&parts, which, &rules))?;
    for r in &renamed {
        println!("{} is now {}", r.from, r.to);
    }
    if write && let Some((pages, _)) = design.undo() {
        design.redo();
        for page in pages {
            let (path, page) = &design.pages[page];
            std::fs::write(path, page.doc.write(Default::default()))?;
        }
    }
    let done = if write { "given" } else { "to give" };
    eprintln!("{} new references {done}", renamed.len());
    Ok(ExitCode::SUCCESS)
}
