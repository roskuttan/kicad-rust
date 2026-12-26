use ecad_board::{BLANK, Board};
use ecad_library::Libraries;
use ecad_roles::Roles;
use ecad_schematic::Design;
use ecad_stackup::{Choice, MOST, Purpose, offer};
use std::path::Path;
use std::process::ExitCode;

/// `ecad layers SCHEMATIC|BOARD [NUMBER]`
pub fn run(path: &str, options: &[&str]) -> crate::Outcome {
    let wish = match options {
        [] => None,
        [n] => Some(number(n)?),
        _ => return Err("expected a number of layers at most".into()),
    };
    let path = Path::new(path);
    let offer = if path.extension().is_some_and(|e| e == "kicad_pcb") {
        let board = Board::open(path)?;
        offer(&board, &Roles::of(&board))
    } else {
        let design = Design::load(path)?;
        let libraries = Libraries::for_project(path.parent().unwrap_or(Path::new("")));
        let board = Board::open_as(&path.with_extension("kicad_pcb"), BLANK)?;
        ecad_finish::stacks(&design, &board, &libraries)?
    };
    let show = wish.map(|n| offer.with(n));
    let show = show.as_ref().unwrap_or(offer.best());
    println!("Best: {} copper layers, because {}\n", offer.best().layers(), offer.best().why);
    if !offer.missing.is_empty() {
        println!("Not counted, as they have no footprint yet: {}\n", offer.missing.join(", "));
    }
    list(show);
    println!();
    for c in offer.choices.iter().chain(show_if_new(&offer.choices, show)) {
        let is_best = c.layers() == offer.best().layers();
        println!("{:>3} layers: {}", c.layers(), if is_best { "the best" } else { &c.why });
        c.loses.iter().for_each(|l| println!("            {l}"));
    }
    Ok(ExitCode::SUCCESS)
}

fn show_if_new<'a>(known: &[Choice], choice: &'a Choice) -> Option<&'a Choice> {
    known.iter().all(|c| c.layers() != choice.layers()).then_some(choice)
}

/// A number of copper layers that somebody typed.
pub fn number(text: &str) -> Result<usize, String> {
    let layers = text.parse().ok().filter(|n: &usize| n.is_multiple_of(2) && (2..=MOST).contains(n));
    layers.ok_or(format!("expected an even number of layers from 2 to {MOST}, not {text}"))
}

/// All layers from the front to the back.
fn list(choice: &Choice) {
    let build = &choice.build;
    println!("{} layers, as {} builds them ({}):", choice.layers(), build.maker, build.name);
    for (i, (layer, purpose)) in choice.copper().iter().zip(&choice.order).enumerate() {
        let what = match purpose {
            Purpose::Tracks => "tracks",
            Purpose::Ground => "ground",
            Purpose::Supply => "supply",
        };
        println!("  {:<7} {what:<7} {:.4} mm copper", layer.name(), build.copper_of(i));
        for ply in build.between.get(i).into_iter().flatten() {
            println!("          {:<7} {:.4} mm, permittivity {}", ply.kind, ply.height, ply.permittivity);
        }
    }
}
