use ecad_advice::{Advisor, SIDE_WAY};
use ecad_board::{Board, Layer};
use ecad_classes::{Class, Plan, Scope, plan_with};
use ecad_intent::{Chain, Doubt};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::BTreeMap;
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
    let advisor = Advisor::new(&board, &rules);
    let plan = plan_with(&board, &rules, &advisor, scope);
    let height = |from: Layer, to: Layer| advisor.lines.stack.distance(from, to);
    plan.classes.iter().for_each(|c| list(&board, c, &height));
    groups(&plan);
    chains(&advisor);
    doubts(&board, &advisor);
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

/// The order in which commands go from chip to chip.
fn chains(advisor: &Advisor) {
    let name = |p: u32| &*advisor.roles.parts[p as usize].reference;
    let mut groups: BTreeMap<Vec<u32>, Vec<&Chain>> = BTreeMap::new();
    for c in &advisor.intent.chains {
        groups.entry(c.memories.iter().map(|r| r.part).collect()).or_default().push(c);
    }
    // With one chip and no resistor there is no order.
    groups.retain(|memories, chains| memories.len() > 1 || chains.iter().any(|c| c.end.is_some()));
    for (memories, chains) in &groups {
        let from = chains.iter().find_map(|c| c.from).map(|r| name(r.part));
        let way: Vec<&str> = from.into_iter().chain(memories.iter().map(|&p| name(p))).collect();
        let open = chains.iter().filter(|c| c.end.is_none()).count();
        let then = if open < chains.len() { ", then to the resistors that end them" } else { "" };
        println!("Commands go {}{then} ({} nets)", way.join(", "), chains.len());
        println!("  in one line from chip to chip, with side ways as short as you can, best below {SIDE_WAY} mm");
        if open > 0 {
            println!("  {open} of them have no resistor behind the last chip. ecad eye says whether they need one");
        }
    }
    if !groups.is_empty() {
        println!();
    }
}

/// What looks like a memory and got nothing of all this.
fn doubts(board: &Board, advisor: &Advisor) {
    let part = |p: u32| {
        let f = &board.footprints[p as usize];
        format!("{} ({})", f.reference(), f.value())
    };
    const NAMES: &str = "  Its symbol has to give the pins their names from the data sheet: DQ0, DQS, CK, A0, BA0, CS";
    for doubt in &advisor.intent.doubts {
        match doubt {
            Doubt::Chip(p, kind) => {
                println!("{} is a {} by its name, but its pins do not say what they do", part(*p), kind.name());
            }
            Doubt::Nets(net, count, parts) => {
                let parts: Vec<String> = parts.iter().map(|&p| part(p)).collect();
                let name = &board.nets[net.0 as usize];
                println!("{count} nets such as {name} are named like those of a memory, but none was found among {}", parts.join(", "));
            }
        }
        println!("  So its lines get no equal lengths, no order and no eyes");
        println!("{NAMES}");
        println!();
    }
}
