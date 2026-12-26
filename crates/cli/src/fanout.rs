use crate::track::{copper_layer, put};
use ecad_advice::Advisor;
use ecad_board::{Board, PadKind};
use ecad_geom::{Nm, parse_mm};
use ecad_route::{Escape, Place, Router, Settings, What, ideas};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::HashSet;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

#[derive(Default)]
struct Options<'a> {
    out: Option<&'a str>,
    wish: Escape,
    only_try: bool,
}

/// How long the search may take. The largest chips need a few seconds.
const PATIENCE: Duration = Duration::from_secs(30);

/// `ecad fanout BOARD PART... [options]`
pub fn run(file: &str, words: &[&str]) -> crate::Outcome {
    let mut board = Board::open(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    let (names, pads, options) = read(&board, words)?;
    let rules = Rules::load(&board, &Places::new(&board));
    let places = Places::with_rules(&board, &rules);
    let advisor = Advisor::new(&board, &rules);
    let new = || {
        let mut router = Router::new(rules.on(&board, &places), Settings::default());
        router.add_pairs(advisor.intent.pairs());
        router
    };
    let out = new().escape(&pads, &options.wish, PATIENCE);
    println!("{}: {}", names.join(", "), out.headline());
    out.says(&board).iter().for_each(|line| println!("  {line}"));
    let troubles = out.troubles(&board);
    for t in &troubles {
        let names: Vec<&str> = t.pads.iter().map(|p| &*p.1).collect();
        println!("  no way out for {}, as {}:\n    {}", names.len(), t.why, names.join(", "));
    }
    if !troubles.is_empty() {
        let found = ideas(new, &pads, &options.wish, out.open().count(), PATIENCE);
        for idea in &found {
            let how = match idea.what {
                What::ViasInPads => "--in-pads",
                What::OwnVia => "leave out --via",
                What::OwnWidth => "leave out --width",
                What::AllLayers => "leave out --layers",
            };
            println!("  tried: {} ({how})", idea.says());
        }
        if found.is_empty() {
            println!("  {}", out.last_word());
        }
    }
    drop((advisor, places));
    drop(rules);
    if options.only_try || out.changes.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    put(&mut board, "Lead pads out", &out.changes, options.out.unwrap_or(file))
}

type Asked<'a> = (Vec<&'a str>, Vec<Place>, Options<'a>);

fn read<'a>(board: &Board, words: &[&'a str]) -> Result<Asked<'a>, String> {
    let mut options = Options::default();
    let (mut names, mut pads) = (Vec::new(), Vec::new());
    let mut words = words.iter().copied();
    while let Some(word) = words.next() {
        let mut value = || words.next().ok_or(format!("expected something after {word}"));
        let length = |w: &str| parse_mm(w).filter(|&l| l > 0).ok_or(format!("{w} is no length in mm"));
        match word {
            "-o" => options.out = Some(value()?),
            "--layers" => {
                let all = value()?.split(',').map(|name| copper_layer(board, name));
                options.wish.layers = Some(all.collect::<Result<_, _>>()?);
            }
            "--width" => options.wish.width = Some(length(value()?)?),
            "--via" => options.wish.via = Some(via(value()?)?),
            "--beyond" => options.wish.beyond = Some(length(value()?)?),
            "--in-pads" => options.wish.vias_in_pads = true,
            "--try" => options.only_try = true,
            _ if word.starts_with('-') => return Err(format!("what is {word}?")),
            _ => {
                pads.extend(pads_of(board, word)?);
                names.push(word);
            }
        }
    }
    if names.is_empty() {
        return Err("expected which part, such as U1, or pads, such as U1.A3".into());
    }
    let mut known = HashSet::new();
    pads.retain(|&p| known.insert(p));
    Ok((names, pads, options))
}

/// A size such as `0.45/0.2`.
fn via(word: &str) -> Result<(Nm, Nm), String> {
    let sizes = word.split_once('/').and_then(|(d, h)| Some((parse_mm(d)?, parse_mm(h)?)));
    let sizes = sizes.filter(|&(d, h)| h > 0 && d > h);
    sizes.ok_or(format!("expected a diameter and a hole in mm such as 0.45/0.2, not {word}"))
}

/// All pads of a part, or those with a number.
fn pads_of(board: &Board, word: &str) -> Result<Vec<Place>, String> {
    let find = |name: &str| board.footprints.iter().position(|f| f.reference().eq_ignore_ascii_case(name));
    let (part, number) = match (find(word), word.rsplit_once('.')) {
        (Some(f), _) => (f, None),
        (None, Some((name, number))) => {
            (find(name).ok_or(format!("there is no part {name} on the board"))?, Some(number))
        }
        (None, None) => return Err(format!("there is no part {word} on the board")),
    };
    let pads = (0..).zip(&board.footprints[part].pads);
    let is_meant = |p: &ecad_board::Pad| p.kind != PadKind::Mechanical && number.is_none_or(|n| p.number == n);
    let pads: Vec<Place> = pads.filter(|(_, p)| is_meant(p)).map(|(i, _)| Place::Pad(part as u32, i)).collect();
    match (pads.is_empty(), number) {
        (false, _) => Ok(pads),
        (true, Some(n)) => Err(format!("{} has no pad {n}", board.footprints[part].reference())),
        (true, None) => Err(format!("{word} has no pads")),
    }
}
