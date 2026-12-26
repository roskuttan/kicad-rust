use ecad_advice::{Advisor, Because, Currents, Verdict};
use ecad_bench::{Bench, Settings, Work};
use ecad_board::{Board, Layer, NetId, Track, Via};
use ecad_geom::{MM, format_mm};
use ecad_rules::Rules;
use ecad_sexpr::markup::unescape;
use ecad_shape::{Places, Shape};
use rayon::prelude::*;
use std::collections::HashSet;
use std::path::Path;
use std::process::ExitCode;

/// A track or a via.
#[derive(Clone, Copy)]
enum Copper<'a> {
    Track(&'a Track),
    Via(&'a Via),
}

/// Says why tracks and vias are as they are: all of them at some places or of some nets, or what
/// could be better on the whole board.
pub fn run(board: &str, places: &[&str]) -> crate::Outcome {
    let board = Board::open(Path::new(board))?;
    let rules = Rules::load(&board, &Places::new(&board));
    let advisor = Advisor::new(&board, &rules);
    // What flows with all chips at their most.
    let bench = Bench::new(&board, &advisor.roles, &advisor.intent, &Settings::default());
    let currents = bench.run(Work::Most).ok().map(|s| bench.at_pads(&s));
    if places.is_empty() {
        all(&board, &advisor, currents.as_ref());
        return Ok(ExitCode::SUCCESS);
    }
    for place in places {
        let found = find(&board, place)?;
        for (copper, because) in answers(&board, &advisor, currents.as_ref(), &found) {
            println!("{}", title(&board, copper));
            because.iter().for_each(tell);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn title(board: &Board, copper: Copper) -> String {
    let at = crate::track::point;
    let net = |n: NetId| unescape(&board.nets[n.0 as usize]);
    match copper {
        Copper::Track(t) => format!(
            "Track of {} on {}, {} mm wide, {} to {}",
            net(t.net),
            layer(board, t.layer),
            format_mm(t.width),
            at(t.start),
            at(t.end)
        ),
        Copper::Via(v) => format!("Via of {} at {}", net(v.net), at(v.position)),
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

fn find<'a>(board: &'a Board, place: &str) -> Result<Vec<Copper<'a>>, String> {
    let point = crate::track::place(place);
    let tracks = board.tracks.iter().map(Copper::Track);
    let all = tracks.chain(board.vias.iter().map(Copper::Via));
    let found: Vec<Copper> = match point {
        Some(p) => {
            let here = Shape::Circle { center: p, radius: MM / 100 };
            all.filter(|c| shape(c).touches(&here, 0)).collect()
        }
        None => {
            let is_it = |n: NetId| {
                let name = unescape(&board.nets[n.0 as usize]);
                name == place || name.rsplit('/').next() == Some(place)
            };
            all.filter(|c| is_it(net(c))).collect()
        }
    };
    if found.is_empty() { Err(format!("there is no track or via at {place}")) } else { Ok(found) }
}

fn net(copper: &Copper) -> NetId {
    match copper {
        Copper::Track(t) => t.net,
        Copper::Via(v) => v.net,
    }
}

fn shape(copper: &Copper) -> Shape {
    match copper {
        Copper::Track(t) => match t.arc() {
            Some(arc) => Shape::arc(arc, t.width),
            None => Shape::track(t.start, t.end, t.width),
        },
        Copper::Via(v) => Shape::Circle { center: v.position, radius: v.size_on(v.top) / 2 },
    }
}

/// The answers for copper, net by net.
fn answers<'a>(
    board: &Board,
    advisor: &Advisor,
    currents: Option<&Currents>,
    all: &[Copper<'a>],
) -> Vec<(Copper<'a>, Vec<Because>)> {
    let mut nets: Vec<NetId> = Vec::new();
    for c in all {
        if !nets.contains(&net(c)) {
            nets.push(net(c));
        }
    }
    let of_net = |&n: &NetId| {
        let Some(about) = advisor.about(board, n, currents) else { return Vec::new() };
        let name = |l: Layer| layer(board, l);
        let own = all.iter().filter(|c| net(c) == n);
        own.map(|c| {
            let because = match c {
                Copper::Track(t) => about.track(t.node, &name),
                Copper::Via(v) => about.via(v, &name),
            };
            (*c, because)
        })
        .collect::<Vec<_>>()
    };
    nets.par_iter().flat_map_iter(of_net).collect()
}

/// What could be better anywhere, and how much is fine.
fn all(board: &Board, advisor: &Advisor, currents: Option<&Currents>) {
    let tracks = board.tracks.iter().map(Copper::Track);
    let every: Vec<Copper> = tracks.chain(board.vias.iter().map(Copper::Via)).collect();
    let answers = answers(board, advisor, currents, &every);
    let (mut flawed, mut open, mut fine) = (0, 0, 0);
    let mut told = HashSet::new();
    for (copper, because) in &answers {
        let has = |v: Verdict| because.iter().any(|b| b.verdict == v);
        match (has(Verdict::Flaw), has(Verdict::Unknown)) {
            (true, _) => flawed += 1,
            (_, true) => open += 1,
            _ => fine += 1,
        }
        // The tracks of one way have the same flaws.
        let new = |b: &&Because| {
            b.verdict == Verdict::Flaw && told.insert((net(copper), b.says.clone()))
        };
        let new: Vec<&Because> = because.iter().filter(new).collect();
        if !new.is_empty() {
            println!("{}", title(board, *copper));
            new.into_iter().for_each(tell);
        }
    }
    println!("{fine} tracks and vias are fine, {flawed} could be better, {open} can't be judged from the board alone");
}
