use ecad_advice::{Advisor, Because, Currents, Laid, Verdict};
use ecad_bench::{Bench, Settings, Work};
use ecad_board::{Board, Layer, NetId};
use ecad_geom::{MM, format_mm};
use ecad_rules::Rules;
use ecad_sexpr::markup::unescape;
use ecad_shape::{Places, Shape};
use std::path::Path;
use std::process::ExitCode;

/// Says why parts, tracks and vias are as they are: all at some places or of some nets, or what
/// could be better on the whole board.
pub fn run(board: &str, places: &[&str]) -> crate::Outcome {
    let board = Board::open(Path::new(board))?;
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    // What flows with all chips at their most.
    let bench = Bench::new(&board, &advisor.roles, &advisor.intent, &Settings::default());
    let state = bench.run(Work::Most).ok();
    let currents = state.as_ref().map(|s| bench.at_pads(s));
    let watts = state.as_ref().map(|s| &s.watts[..]);
    if places.is_empty() {
        all(&board, &advisor, currents.as_ref(), watts);
        return Ok(ExitCode::SUCCESS);
    }
    let name = |l: Layer| layer(&board, l);
    let isolation = ecad_isolation::Reasons::new(&board, &advisor.roles);
    for place in places {
        let mut parts = board.footprints.iter().zip(0..);
        if let Some((_, i)) = parts.find(|(f, _)| f.reference() == *place) {
            println!("{place}");
            advisor.parts(&board, watts).why(i).iter().for_each(tell);
            isolation.of_part(&board, i).iter().for_each(tell);
            continue;
        }
        let found = find(&board, place)?;
        for (copper, because) in advisor.reasons(&board, currents.as_ref(), &found, &name) {
            println!("{}", title(&board, copper));
            because.iter().for_each(tell);
            isolation.of_copper(&board, copper.net(), copper.node()).iter().for_each(tell);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn title(board: &Board, copper: Laid) -> String {
    let at = crate::track::point;
    let net = |n: NetId| unescape(&board.nets[n.0 as usize]);
    match copper {
        Laid::Track(t) => format!(
            "Track of {} on {}, {} mm wide, {} to {}",
            net(t.net),
            layer(board, t.layer),
            format_mm(t.width),
            at(t.start),
            at(t.end)
        ),
        Laid::Via(v) => format!("Via of {} at {}", net(v.net), at(v.position)),
    }
}

fn tell(b: &Because) {
    let sign = match b.verdict {
        Verdict::Fact => ' ',
        Verdict::Good => '+',
        Verdict::Flaw => '!',
        Verdict::Unknown => '?',
    };
    println!("  {sign} {}", b.says);
    if let Some(fix) = &b.fix {
        println!("    [{}]", fix.label);
    }
}

fn layer(board: &Board, layer: Layer) -> String {
    let own = board.layers.iter().find(|l| l.layer == layer);
    own.and_then(|l| l.user_name.clone()).unwrap_or_else(|| layer.name())
}

fn find<'a>(board: &'a Board, place: &str) -> Result<Vec<Laid<'a>>, String> {
    let point = crate::track::place(place);
    let tracks = board.tracks.iter().map(Laid::Track);
    let all = tracks.chain(board.vias.iter().map(Laid::Via));
    let found: Vec<Laid> = match point {
        Some(p) => {
            let here = Shape::Circle { center: p, radius: MM / 100 };
            all.filter(|c| shape(c).touches(&here, 0)).collect()
        }
        None => {
            let is_it = |n: NetId| {
                let name = unescape(&board.nets[n.0 as usize]);
                name == place || name.rsplit('/').next() == Some(place)
            };
            all.filter(|c| is_it(c.net())).collect()
        }
    };
    if found.is_empty() { Err(format!("there is no part, track or via at {place}")) } else { Ok(found) }
}

fn shape(copper: &Laid) -> Shape {
    match copper {
        Laid::Track(t) => match t.arc() {
            Some(arc) => Shape::arc(arc, t.width),
            None => Shape::track(t.start, t.end, t.width),
        },
        Laid::Via(v) => Shape::Circle { center: v.position, radius: v.size_on(v.top) / 2 },
    }
}

/// What could be better anywhere, and how much is fine.
fn all(board: &Board, advisor: &Advisor, currents: Option<&Currents>, watts: Option<&[f64]>) {
    let judged = advisor.judge(board, currents, watts, &|l| layer(board, l));
    let tracks = board.tracks.iter().map(Laid::Track);
    let every: Vec<Laid> = tracks.chain(board.vias.iter().map(Laid::Via)).collect();
    let mut last = None;
    for flaw in &judged.flaws {
        if last != Some(flaw.node) {
            if let Some(part) = flaw.part {
                println!("{}", board.footprints[part as usize].reference());
            }
            let piece = every.iter().find(|p| p.node() == flaw.node);
            piece.iter().for_each(|p| println!("{}", title(board, **p)));
        }
        last = Some(flaw.node);
        tell(&flaw.because);
    }
    let (fine, flawed, open) = (judged.fine, judged.flawed, judged.open);
    print!("{fine} parts, tracks and vias are fine, {flawed} could be better, ");
    println!("{open} can't be judged from the board alone");
}
