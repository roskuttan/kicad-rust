use ecad_board::{Board, Layer};
use ecad_classes::{Class, Plan, Scope, plan_with};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::path::Path;
use std::process::ExitCode;

/// `ecad signals BOARD [--set] [--all]`
pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let (mut set, mut scope) = (false, Scope::Open);
    for o in options {
        match *o {
            "--set" => set = true,
            "--all" => scope = Scope::All,
            _ => return Err(format!("unknown option {o}").into()),
        }
    }
    let path = Path::new(path);
    let board = Board::open(path)?;
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = ecad_advice::Advisor::new(&board, &rules);
    let plan = plan_with(&board, &rules, &advisor, scope);
    let height = |from: Layer, to: Layer| advisor.lines.stack.distance(from, to);
    plan.classes.iter().for_each(|c| list(&board, c, &height));
    groups(&plan);
    if !plan.kept.is_empty() {
        println!("{} fast nets are in net classes that somebody chose; --all looks at them too", plan.kept.len());
    }
    if let Some(s) = plan.smallest {
        let mm = |nm| f64::from(nm) / 1e6;
        println!("The board setup has to allow tracks of {} mm and gaps of {} mm, as makers do", mm(s.width), mm(s.gap));
    }
    if plan.is_empty() {
        println!("Nothing to set");
    } else if set {
        plan.store(path)?;
        println!("Set as net classes, tuning profiles and rules beside {}", path.display());
    }
    Ok(ExitCode::SUCCESS)
}

fn list(board: &Board, class: &Class, height: &dyn Fn(Layer, Layer) -> Option<f64>) {
    let count = class.nets.len();
    println!("{} ({count} {})", class.name, if count == 1 { "net" } else { "nets" });
    println!("  {}", class.why());
    for line in &class.lines {
        let name = |l: Layer| {
            let def = board.layers.iter().find(|d| d.layer == l);
            def.and_then(|d| d.user_name.clone()).unwrap_or_else(|| l.name().to_string())
        };
        println!("  {:<7} {}", name(line.layer), line.why(|over| height(line.layer, over), name));
    }
    println!();
}

fn groups(plan: &Plan) {
    for g in &plan.groups {
        println!("{} ({} nets): equally long within {} ps", g.name, g.nets.len(), g.most);
        println!("  {}", g.why);
        for (from, to) in &g.ways {
            println!("  from {from} to {to}");
        }
    }
    if !plan.groups.is_empty() {
        println!();
    }
}
